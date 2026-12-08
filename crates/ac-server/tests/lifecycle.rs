//! Session lifecycle: driver crashes, resume, restart repair, idle actors,
//! configuration, update, delete and the server feed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::events::EventPayload;
use ac_protocol::methods::{
    AgentList, AgentListParams, AgentProbe, AgentProbeParams, ServerSubscribe,
    ServerSubscribeParams, SessionDelete, SessionDeleteParams, SessionGet, SessionGetParams,
    SessionSetConfig, SessionSetConfigParams, SessionUpdate, SessionUpdateParams, TurnSteer,
    TurnSteerParams,
};
use ac_protocol::model::{
    Availability, ConfigEffect, ItemStatus, SessionStatus, StopReason, TurnStatus,
};
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{AgentId, ErrorCode};
use ac_server::Limits;
use ac_server::testing::TestServer;
use common::*;
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn a_driver_crash_fails_the_turn_and_the_session_resumes() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "first prompt").await;
    let events = run_turn(&mut c, &s.id, "script: fatal").await;
    let turn = turn_completed(&events);
    assert_eq!(turn.status, TurnStatus::Failed);
    assert_eq!(turn.stop_reason, Some(StopReason::Error));
    assert!(turn.error.unwrap().contains("crashed"));
    // The in-progress command was cancelled.
    assert!(
        completed_items(&events)
            .iter()
            .any(|i| i.status == ItemStatus::Cancelled)
    );
    let more = c.until("session.updated").await.unwrap();
    let EventPayload::SessionUpdated(p) = &more.last().unwrap().payload else {
        panic!()
    };
    assert_eq!(p.status, Some(SessionStatus::Error));
    assert!(p.error.is_some());
    // The next turn reopens the driver with the stored resume token: the
    // conversation still has the earlier prompts.
    let events = run_turn(&mut c, &s.id, "script: history").await;
    let text = agent_texts(&events).join("\n");
    assert!(text.contains("first prompt"), "{text}");
    let s = c
        .call::<SessionGet>(SessionGetParams { session_id: s.id })
        .await
        .unwrap()
        .session;
    assert_eq!(s.status, SessionStatus::Idle);
    assert_eq!(s.error, None);
}

#[tokio::test(start_paused = true)]
async fn restart_repairs_sessions_left_mid_turn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = ac_store::Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "before the crash").await;
    start(&mut c, &s.id, "script: permission").await;
    let mut seen = c.until("request.opened").await.unwrap();
    seen.extend(c.take_events());
    let last_seq = seen.iter().filter_map(|e| e.seq).max().unwrap();

    // "Restart": a new server on the same database file. (The first one
    // stays blocked on its request; it writes nothing more.)
    let store2 = ac_store::Store::open(&path).await.unwrap();
    let ts2 = TestServer::builder().store(store2).start().await.unwrap();
    let mut d = ts2.client().await.unwrap();
    let got = d
        .call::<SessionGet>(SessionGetParams {
            session_id: s.id.clone(),
        })
        .await
        .unwrap()
        .session;
    assert_eq!(got.status, SessionStatus::Idle);
    let r = subscribe(&mut d, &s.id, Some(last_seq)).await;
    let SessionSubscribeResult::Replay(r) = r else {
        panic!("expected a replay")
    };
    let t = types(&r.events);
    assert!(t.contains(&"item.completed"));
    assert!(t.contains(&"request.resolved"));
    assert!(t.contains(&"turn.completed"));
    let turn = turn_completed(&r.events);
    assert_eq!(turn.status, TurnStatus::Failed);
    assert!(r.in_flight.is_empty());
    // And it works again, resumed with the stored token in a new driver.
    // (The mock's token carries the history as of when it was issued, so
    // the mock cannot show the earlier prompts here; a real harness keeps
    // its own history.)
    let events = run_turn(&mut d, &s.id, "after").await;
    assert_eq!(agent_texts(&events), vec!["You said: after"]);
    // Indexes are never reused.
    assert_eq!(turn_completed(&events).index, 2);
}

#[tokio::test(start_paused = true)]
async fn shutdown_mid_turn_leaves_the_store_consistent() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    start(&mut c, &s.id, "script: interrupt").await;
    ts.server.shutdown().await;
    assert_eq!(ts.server.live_sessions(), 0);
    // Read straight from the store: no turn is left running.
    let turns = ts.server.store().session_turns(s.id.clone()).await.unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].status, TurnStatus::Interrupted);
    let got = ts
        .server
        .store()
        .session(s.id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.status, SessionStatus::Idle);

    // Two clients racing to bring the session back see one history.
    let mut d = ts.client().await.unwrap();
    let (a, b) = tokio::join!(
        subscribe(&mut c, &s.id, Some(0)),
        subscribe(&mut d, &s.id, Some(0))
    );
    for r in [a, b] {
        let SessionSubscribeResult::Replay(r) = r else {
            panic!("expected a replay")
        };
        let ended = r
            .events
            .iter()
            .filter(|e| e.event_type() == "turn.completed")
            .count();
        assert_eq!(ended, 1);
    }
    let events = run_turn(&mut c, &s.id, "again").await;
    assert_eq!(turn_completed(&events).index, 1);
}

#[tokio::test(start_paused = true)]
async fn idle_actors_stop_and_come_back() {
    let limits = Limits {
        idle_timeout: Duration::from_secs(5),
        ..Limits::default()
    };
    let ts = TestServer::builder().limits(limits).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    assert_eq!(ts.server.live_sessions(), 1);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(ts.server.live_sessions(), 0);
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "hello again").await;
    assert_eq!(agent_texts(&events), vec!["You said: hello again"]);
    // A subscriber keeps it alive.
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(ts.server.live_sessions(), 1);
}

#[tokio::test(start_paused = true)]
async fn config_update_delete_and_the_server_feed() {
    let ts = TestServer::builder()
        .mock_agent(
            "restart",
            json!({"config_effects": {"model": "restart_required"}}),
        )
        .mock_agent("nosteer", json!({"capabilities": {"steer": false}}))
        .start()
        .await
        .unwrap();
    let mut feed = ts.client().await.unwrap();
    feed.call::<ServerSubscribe>(ServerSubscribeParams {})
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "restart").await;
    let created = feed.until("session.created").await.unwrap();
    assert_eq!(created.len(), 1);
    subscribe(&mut c, &s.id, None).await;

    let r = c
        .call::<SessionSetConfig>(SessionSetConfigParams {
            session_id: s.id.clone(),
            key: "model".into(),
            value: "mock-large".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(r.effect, ConfigEffect::RestartRequired);
    assert_eq!(r.config.model.as_deref(), Some("mock-large"));
    let r = c
        .call::<SessionSetConfig>(SessionSetConfigParams {
            session_id: s.id.clone(),
            key: "effort".into(),
            value: "high".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(r.effect, ConfigEffect::NextTurn);
    let err = c
        .call::<SessionSetConfig>(SessionSetConfigParams {
            session_id: s.id.clone(),
            key: "no_such_option".into(),
            value: true.into(),
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::UNSUPPORTED);

    let u = c
        .call::<SessionUpdate>(SessionUpdateParams {
            session_id: s.id.clone(),
            title: Some("renamed".into()),
            archived: None,
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(u.session.title.as_deref(), Some("renamed"));
    let changed = feed.until("session.changed").await.unwrap();
    assert!(changed.iter().any(|e| matches!(&e.payload, EventPayload::SessionChanged(d) if d.session.title.as_deref() == Some("renamed"))));

    // Steer needs the capability.
    let n = create(&ts, &mut c, "nosteer").await;
    start(&mut c, &n.id, "script: permission").await;
    let err = c
        .call::<TurnSteer>(TurnSteerParams {
            session_id: n.id.clone(),
            input: text("more"),
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::UNSUPPORTED);
    assert_eq!(
        err.rpc()
            .unwrap()
            .data
            .as_ref()
            .unwrap()
            .capability
            .as_deref(),
        Some("steer")
    );
    // ...and a running turn on a session that has it.
    let err = c
        .call::<TurnSteer>(TurnSteerParams {
            session_id: s.id.clone(),
            input: text("more"),
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_STATE);
    start(&mut c, &s.id, "script: permission").await;
    c.call::<TurnSteer>(TurnSteerParams {
        session_id: s.id.clone(),
        input: text("also this"),
        idempotency_key: None,
    })
    .await
    .unwrap();

    c.call::<SessionDelete>(SessionDeleteParams {
        session_id: s.id.clone(),
        idempotency_key: None,
    })
    .await
    .unwrap();
    feed.until("session.deleted").await.unwrap();
    let err = c
        .call::<SessionGet>(SessionGetParams {
            session_id: s.id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::NOT_FOUND);
}

#[tokio::test(start_paused = true)]
async fn agents_are_listed_and_probed() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let list = c
        .call::<AgentList>(AgentListParams::default())
        .await
        .unwrap();
    assert_eq!(list.agents.len(), 1);
    assert_eq!(list.agents[0].availability, Availability::NotProbed);
    let probed = c
        .call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from("mock"),
            project_id: None,
        })
        .await
        .unwrap();
    assert_eq!(probed.agent.availability, Availability::Available);
    assert!(!probed.agent.models.is_empty());
    let err = c
        .call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from("ghost"),
            project_id: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::NOT_FOUND);
}

#[derive(Default)]
struct Counts(std::sync::Mutex<Vec<String>>);

impl ac_server::Observer for Counts {
    fn session_started(&self, driver: &ac_protocol::DriverKind) {
        self.0.lock().unwrap().push(format!("started:{driver}"));
    }
    fn turn_finished(&self, driver: &ac_protocol::DriverKind, status: &TurnStatus) {
        self.0
            .lock()
            .unwrap()
            .push(format!("turn:{driver}:{status}"));
    }
    fn client_connected(&self, kind: &ac_protocol::model::ClientKind) {
        self.0.lock().unwrap().push(format!("client:{kind}"));
    }
    fn driver_crash(&self, driver: &ac_protocol::DriverKind) {
        self.0.lock().unwrap().push(format!("crash:{driver}"));
    }
}

#[tokio::test(start_paused = true)]
async fn the_observer_sees_counts_by_kind() {
    let counts = std::sync::Arc::new(Counts::default());
    let ts = TestServer::builder()
        .observer(counts.clone())
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "hi").await;
    run_turn(&mut c, &s.id, "script: fatal").await;
    let seen = counts.0.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            "client:other",
            "started:mock",
            "turn:mock:completed",
            "crash:mock",
            "turn:mock:failed"
        ]
    );
}
