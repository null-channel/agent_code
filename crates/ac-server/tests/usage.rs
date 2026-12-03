//! Usage rows and totals with reported and estimated cost, live usage, and
//! days in the local zone.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_llm::Catalog;
use ac_protocol::events::EventPayload;
use ac_protocol::model::CostSource;
use ac_server::config::AgentDefinition;
use ac_server::services::usage::{CatalogUsage, LocalZone};
use ac_server::testing::TestServer;
use common::*;
use serde_json::{Value, json};
use time::UtcOffset;

const CATALOG: &str = r#"{
  "schema": 1,
  "as_of": "2026-11-01",
  "models": {
    "mock/mock-small": {
      "context_window": 100000,
      "max_output_tokens": 4096,
      "price": {"input": 1.0, "output": 2.0, "cache_read": 0.0, "cache_write": null},
      "as_of": "2026-11-01"
    }
  }
}"#;

fn no_cost_agent() -> AgentDefinition {
    AgentDefinition::new("nocost", "mock", "No cost").with_settings(
        json!({"capabilities": {"cost": "none"}})
            .as_object()
            .unwrap()
            .clone(),
    )
}

async fn server(zone: LocalZone) -> TestServer {
    let catalog = Arc::new(Catalog::from_json(CATALOG).unwrap());
    TestServer::builder()
        .mock_agent("mock", json!({}))
        .agent(no_cost_agent())
        .usage(Arc::new(CatalogUsage::new(catalog)))
        .usage_zone(zone)
        .start()
        .await
        .unwrap()
}

fn cost(v: &Value) -> (f64, String) {
    (
        v["cost"]["amount"].as_f64().unwrap(),
        v["cost"]["source"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test(start_paused = true)]
async fn rows_and_totals_carry_reported_and_estimated_costs() {
    let ts = server(LocalZone::utc()).await;
    let mut c = ts.client().await.unwrap();
    let reported = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &reported.id, None).await;
    let t = turn_completed(&run_turn(&mut c, &reported.id, "a").await);
    let rc = t.usage.cost.clone().unwrap();
    assert_eq!(rc.source, CostSource::Reported);
    assert!((rc.amount - 0.0012).abs() < 1e-9);
    assert!(t.usage.duration_ms.is_some());
    assert_eq!(t.usage.tool_calls, Some(0));

    let estimated = create(&ts, &mut c, "nocost").await;
    subscribe(&mut c, &estimated.id, None).await;
    let t = turn_completed(&run_turn(&mut c, &estimated.id, "b").await);
    let ec = t.usage.cost.clone().unwrap();
    assert_eq!(ec.source, CostSource::Estimated);
    // 120 input tokens at $1/M and 30 output tokens at $2/M.
    assert!((ec.amount - 0.00018).abs() < 1e-9, "{ec:?}");

    let rows = c.request("usage/turns", json!({})).await.unwrap();
    let items = rows["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let by_agent = |id: &str| items.iter().find(|r| r["agent_id"] == id).unwrap()["usage"].clone();
    assert_eq!(cost(&by_agent("mock")).1, "reported");
    assert_eq!(cost(&by_agent("nocost")).1, "estimated");

    let sum = c
        .request("usage/summary", json!({"group_by": "agent"}))
        .await
        .unwrap();
    let (total, source) = cost(&sum["total"]["usage"]);
    assert!((total - 0.00138).abs() < 1e-9, "{total}");
    assert_eq!(source, "estimated", "a sum with an estimate is an estimate");
    assert_eq!(sum["total"]["turns"], 2);
    let keys: Vec<&str> = sum["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["mock", "nocost"], "largest cost first");
}

#[tokio::test(start_paused = true)]
async fn live_usage_is_completed_during_the_turn() {
    let ts = server(LocalZone::utc()).await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "nocost").await;
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "script: usage").await;
    let live: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.payload {
            EventPayload::UsageUpdated(u) => Some(u.usage.clone()),
            _ => None,
        })
        .collect();
    assert!(!live.is_empty());
    for u in &live {
        assert!(u.duration_ms.is_some());
        // The agent reports no cost; the running figure is estimated.
        let c = u.cost.as_ref().expect("a live estimate");
        assert_eq!(c.source, CostSource::Estimated);
    }
    // The script reports tokens per model; the catalog prices mock-small.
    let last = turn_completed(&events).usage;
    assert!(last.models.iter().any(|m| {
        m.model == "mock-small"
            && m.cost
                .as_ref()
                .is_some_and(|c| c.source == CostSource::Estimated)
    }));
}

#[tokio::test(start_paused = true)]
async fn days_are_grouped_in_the_local_zone() {
    // Far enough east that the local day differs from UTC for part of
    // every day; compare with the zone's own idea of today.
    let offset = UtcOffset::from_hms(14, 0, 0).unwrap();
    let ts = server(LocalZone::Fixed(offset)).await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let t = turn_completed(&run_turn(&mut c, &s.id, "a").await);
    let sum = c
        .request("usage/summary", json!({"group_by": "day"}))
        .await
        .unwrap();
    let groups = sum["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    let want = LocalZone::Fixed(offset).day_key(t.started_at);
    assert_eq!(groups[0]["key"], want);
    // The same rows in UTC may fall on another day; the zone decides.
    let rule = LocalZone::Rule(Arc::new(move |_| offset));
    let ts2 = server(rule).await;
    let mut d = ts2.client().await.unwrap();
    let s2 = create(&ts2, &mut d, "mock").await;
    subscribe(&mut d, &s2.id, None).await;
    let t2 = turn_completed(&run_turn(&mut d, &s2.id, "b").await);
    let sum = d
        .request("usage/summary", json!({"group_by": "day"}))
        .await
        .unwrap();
    assert_eq!(
        sum["groups"][0]["key"],
        LocalZone::Fixed(offset).day_key(t2.started_at)
    );
}
