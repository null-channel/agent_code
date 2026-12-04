//! Automatic session titles (sessions-and-projects.md section 2): the
//! provisional title from the first prompt, the agent's title replacing it,
//! a person's title winning, `OpenParams.title`, and the `title` usage row
//! in the store and the usage queries.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use std::sync::Arc;

use ac_llm::Catalog;
use ac_protocol::events::{Event, EventPayload};
use ac_protocol::methods::{
    SessionCreate, SessionCreateParams, SessionUpdate, SessionUpdateParams, UsagePurpose,
    UsageTurnsParams,
};
use ac_protocol::model::{ContentBlock, CostSource, OptionResolution, Resolution, Session};
use ac_protocol::{AgentId, SessionId};
use ac_server::config::AgentDefinition;
use ac_server::services::usage::CatalogUsage;
use ac_server::testing::{TestClient, TestServer};
use common::*;
use project::Recorder;
use serde_json::{Value, json};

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

/// What the title call costs in the scripts: 1000 input and 500 output
/// tokens on mock-small, no cost reported (so it is estimated: $0.002).
fn title_usage() -> Value {
    json!({
        "tokens": {"input": 1000, "output": 500},
        "context": {"used": 99999, "size": 100000},
        "models": [{"model": "mock-small", "tokens": {"input": 1000, "output": 500}}]
    })
}

/// Mock settings whose default script names the session with `title`
/// (after a permission request when `ask` is set).
fn titler(title: &str, ask: bool) -> Value {
    let name = json!({"op": "session_title", "title": title, "usage": title_usage()});
    let steps = if ask {
        json!([
            {"op": "request",
             "request": {"id": "p1", "liveness": "live", "kind": "permission",
                         "permission": {"title": "Go on?", "options": [
                           {"id": "allow", "label": "Allow", "kind": "allow_once"}]}},
             "on": {"allow": [name]}},
            {"op": "message", "text": "done"}
        ])
    } else {
        json!([
            {"op": "message", "text": "done"},
            name,
            {"op": "end", "usage": {
                "tokens": {"input": 50, "output": 5},
                "context": {"used": 500, "size": 100000}}}
        ])
    };
    json!({
        "capabilities": {"cost": "none"},
        "script": "titled",
        "scripts": {"titled": {"steps": steps}}
    })
}

async fn server(settings: Value) -> TestServer {
    let catalog = Arc::new(Catalog::from_json(CATALOG).unwrap());
    TestServer::builder()
        .mock_agent("mock", settings)
        .usage(Arc::new(CatalogUsage::new(catalog)))
        .start()
        .await
        .unwrap()
}

async fn create_titled(
    ts: &TestServer,
    c: &mut TestClient,
    agent: &str,
    title: Option<&str>,
) -> Session {
    c.call::<SessionCreate>(SessionCreateParams {
        project_id: ts.project.id.clone(),
        agent_id: AgentId::from(agent),
        workspace: None,
        config: None,
        title: title.map(str::to_owned),
        idempotency_key: None,
    })
    .await
    .unwrap()
    .session
}

/// A client on the server feed and the session's stream.
async fn watching(ts: &TestServer, title: Option<&str>) -> (TestClient, Session) {
    let mut c = ts.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let s = create_titled(ts, &mut c, "mock", title).await;
    subscribe(&mut c, &s.id, None).await;
    c.take_events();
    (c, s)
}

/// Titles in `session.updated` events, in order.
fn updated_titles(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match &e.payload {
            EventPayload::SessionUpdated(p) => p.title.clone(),
            _ => None,
        })
        .collect()
}

/// Titles in the feed's `session.changed` events, in order, one per change
/// of title (status changes repeat the current title).
fn changed_titles(events: &[Event], sid: &SessionId) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = Vec::new();
    for e in events {
        if let EventPayload::SessionChanged(d) = &e.payload
            && d.session.id == *sid
            && out.last() != Some(&d.session.title)
        {
            out.push(d.session.title.clone());
        }
    }
    out
}

async fn session(c: &mut TestClient, sid: &SessionId) -> Session {
    let v = c
        .request("session/get", json!({"session_id": sid}))
        .await
        .unwrap();
    serde_json::from_value(v["session"].clone()).unwrap()
}

async fn rename(c: &mut TestClient, sid: &SessionId, title: &str) {
    c.call::<SessionUpdate>(SessionUpdateParams {
        session_id: sid.clone(),
        title: Some(title.into()),
        archived: None,
        idempotency_key: None,
    })
    .await
    .unwrap();
}

/// Lets the server run, then returns what arrived.
async fn drain(c: &mut TestClient) -> Vec<Event> {
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    c.poll().unwrap();
    c.take_events()
}

async fn title_rows(ts: &TestServer) -> Vec<ac_protocol::methods::UsageRow> {
    ts.server
        .store()
        .usage_turns(UsageTurnsParams::default())
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|r| r.purpose == UsagePurpose::Title)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_first_prompt_names_the_session_then_the_agent_does() {
    let ts = server(titler("\"Title: Fix the login bug.\"", false)).await;
    let (mut c, s) = watching(&ts, None).await;
    assert_eq!(s.title, None);

    let prompt =
        "\n  Why   does the login\tpage reject valid passwords after an upgrade to v2?\nmore";
    let mut events = run_turn(&mut c, &s.id, prompt).await;
    events.extend(drain(&mut c).await);
    let provisional = "Why does the login page reject valid passwords after an…";
    assert!(provisional.chars().count() <= 60);
    // Once each, on the session stream and the server feed.
    assert_eq!(
        updated_titles(&events),
        vec![provisional.to_owned(), "Fix the login bug".to_owned()]
    );
    assert_eq!(
        changed_titles(&events, &s.id),
        vec![
            Some(provisional.to_owned()),
            Some("Fix the login bug".to_owned())
        ]
    );
    // The provisional title came with the turn's start: before any item of
    // the agent's.
    let first_title = events
        .iter()
        .position(|e| matches!(&e.payload, EventPayload::SessionUpdated(p) if p.title.is_some()))
        .unwrap();
    let turn_started = events
        .iter()
        .position(|e| matches!(e.payload, EventPayload::TurnStarted(_)))
        .unwrap();
    assert!(first_title > turn_started);
    assert!(
        events[turn_started..first_title]
            .iter()
            .all(|e| !matches!(&e.payload, EventPayload::ItemStarted(d) if matches!(d.item.body, ac_protocol::model::ItemBody::AgentMessage(_))))
    );
    assert_eq!(
        session(&mut c, &s.id).await.title.as_deref(),
        Some("Fix the login bug")
    );

    // The title row: in the store with purpose `title`, outside any turn,
    // priced from the model it names, with no context.
    let rows = title_rows(&ts).await;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.turn_id, None);
    assert_eq!(row.model.as_deref(), Some("mock-small"));
    assert_eq!(row.usage.context, None);
    assert_eq!(row.usage.duration_ms, None);
    let cost = row.usage.cost.clone().unwrap();
    assert_eq!(cost.source, CostSource::Estimated);
    assert!((cost.amount - 0.002).abs() < 1e-9, "{cost:?}");

    // usage/summary counts its tokens and cost but not as a turn; the
    // context is still the turn's.
    let turn = turn_completed(&events);
    let sum = c
        .request("usage/summary", json!({"group_by": "session"}))
        .await
        .unwrap();
    assert_eq!(sum["total"]["turns"], 1);
    let total_in = sum["total"]["usage"]["tokens"]["input"].as_u64().unwrap();
    let turn_in = turn.usage.tokens.unwrap().input.unwrap();
    assert_eq!(total_in, turn_in + 1000);
    let total_cost = sum["total"]["usage"]["cost"]["amount"].as_f64().unwrap();
    let turn_cost = turn.usage.cost.as_ref().map_or(0.0, |c| c.amount);
    assert!((total_cost - (turn_cost + 0.002)).abs() < 1e-9);
    assert_eq!(
        serde_json::to_value(turn.usage.context).unwrap(),
        sum["total"]["usage"]["context"]
    );
    assert_eq!(
        sum["total"]["usage"]["duration_ms"]["total"].as_u64(),
        turn.usage.duration_ms.map(|d| d.total)
    );
    // The session's own totals include it too.
    let stored = session(&mut c, &s.id).await;
    assert_eq!(stored.usage.tokens.unwrap().input, Some(total_in));

    // usage/turns lists it as what it is: purpose `title`, no turn.
    let page = c.request("usage/turns", json!({})).await.unwrap();
    let items = page["items"].as_array().unwrap();
    let turns: Vec<&Value> = items.iter().filter(|r| r["purpose"] == "turn").collect();
    assert_eq!(turns.len(), 1);
    let titles: Vec<&Value> = items.iter().filter(|r| r["purpose"] == "title").collect();
    assert_eq!(titles.len(), 1);
    assert!(titles[0].get("turn_id").is_none());
}

#[tokio::test(start_paused = true)]
async fn a_rename_between_the_two_wins_and_the_usage_is_still_recorded() {
    let ts = server(titler("Agent title", true)).await;
    let (mut c, s) = watching(&ts, None).await;
    start(&mut c, &s.id, "Tidy the build").await;
    let events = c.until("request.opened").await.unwrap();
    assert_eq!(updated_titles(&events), vec!["Tidy the build".to_owned()]);
    let req = opened_request(&events).unwrap();

    rename(&mut c, &s.id, "Mine").await;
    respond(
        &mut c,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    let mut events = c.until("turn.completed").await.unwrap();
    events.extend(drain(&mut c).await);
    // The rename's own event, and nothing from the agent.
    assert_eq!(updated_titles(&events), vec!["Mine".to_owned()]);
    assert_eq!(session(&mut c, &s.id).await.title.as_deref(), Some("Mine"));
    assert_eq!(title_rows(&ts).await.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_session_created_with_a_title_keeps_it() {
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(
            AgentDefinition::new("mock", "rec", "Recorded")
                .with_settings(titler("Agent title", false).as_object().unwrap().clone()),
        )
        .start()
        .await
        .unwrap();
    let (mut c, s) = watching(&ts, Some("Chosen")).await;
    assert_eq!(rec.opened()[0].title.as_deref(), Some("Chosen"));
    let mut events = run_turn(&mut c, &s.id, "Something else entirely").await;
    events.extend(drain(&mut c).await);
    assert!(updated_titles(&events).is_empty());
    assert_eq!(
        session(&mut c, &s.id).await.title.as_deref(),
        Some("Chosen")
    );
    // The agent's title is ignored; what it cost is not.
    assert_eq!(title_rows(&ts).await.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_provisional_title_is_not_passed_to_the_driver() {
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(
            AgentDefinition::new("mock", "rec", "Recorded").with_settings(
                json!({"config_effects": {"effort": "restart_required"}})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .start()
        .await
        .unwrap();
    let (mut c, s) = watching(&ts, None).await;
    run_turn(&mut c, &s.id, "First prompt").await;
    assert_eq!(
        session(&mut c, &s.id).await.title.as_deref(),
        Some("First prompt")
    );
    // A config change that needs a restart reopens the driver.
    reopen(&mut c, &s.id, "high").await;
    let opens = rec.opened();
    assert_eq!(opens.len(), 2, "the driver was reopened");
    assert!(opens.iter().all(|o| o.title.is_none()));

    // After a rename, the person's title is passed.
    rename(&mut c, &s.id, "Named").await;
    reopen(&mut c, &s.id, "low").await;
    let opens = rec.opened();
    assert_eq!(opens.len(), 3);
    assert_eq!(opens[2].title.as_deref(), Some("Named"));
}

/// Reopens the session's driver session: a config change the agent says
/// needs a restart.
async fn reopen(c: &mut TestClient, sid: &SessionId, value: &str) {
    c.request(
        "session/set_config",
        json!({"session_id": sid, "key": "effort", "value": value}),
    )
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_prompt_without_text_leaves_the_session_untitled() {
    let ts = server(json!({})).await;
    let (mut c, s) = watching(&ts, None).await;
    let file: ContentBlock =
        serde_json::from_value(json!({"type": "file", "path": "README.md"})).unwrap();
    c.request(
        "turn/start",
        json!({"session_id": s.id, "input": [file, {"type": "text", "text": "  \n "}]}),
    )
    .await
    .unwrap();
    let mut events = c.until("turn.completed").await.unwrap();
    events.extend(drain(&mut c).await);
    assert!(updated_titles(&events).is_empty());
    assert_eq!(session(&mut c, &s.id).await.title, None);

    let mut events = run_turn(&mut c, &s.id, "Now with words").await;
    events.extend(drain(&mut c).await);
    assert_eq!(updated_titles(&events), vec!["Now with words".to_owned()]);
    assert_eq!(
        changed_titles(&events, &s.id),
        vec![Some("Now with words".to_owned())]
    );
}

#[tokio::test(start_paused = true)]
async fn only_the_first_agent_title_counts() {
    let event = |title: &str| {
        json!({"op": "emit", "event": {"type": "session_title", "title": title,
                                       "usage": {"tokens": {"input": 10, "output": 1}}}})
    };
    let ts = server(json!({
        "script": "twice",
        "scripts": {"twice": {"steps": [event("First"), event("Second")]}}
    }))
    .await;
    let (mut c, s) = watching(&ts, None).await;
    let mut events = run_turn(&mut c, &s.id, "Hello there").await;
    events.extend(drain(&mut c).await);
    assert_eq!(
        updated_titles(&events),
        vec!["Hello there".to_owned(), "First".to_owned()]
    );
    assert_eq!(session(&mut c, &s.id).await.title.as_deref(), Some("First"));
    // A driver names a session once: the second event adds no row either.
    assert_eq!(title_rows(&ts).await.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_empty_tidied_title_is_ignored() {
    let ts = server(json!({
        "script": "empty",
        "scripts": {"empty": {"steps": [{"op": "session_title", "title": "\"\""}]}}
    }))
    .await;
    let (mut c, s) = watching(&ts, None).await;
    let mut events = run_turn(&mut c, &s.id, "Keep me").await;
    events.extend(drain(&mut c).await);
    assert_eq!(updated_titles(&events), vec!["Keep me".to_owned()]);
    assert!(title_rows(&ts).await.is_empty(), "no usage, no row");
}
