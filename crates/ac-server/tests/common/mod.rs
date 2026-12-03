//! Shared helpers for the server's black-box tests.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::methods::{
    RequestRespond, RequestRespondParams, SessionCreate, SessionCreateParams, SessionSubscribe,
    SessionSubscribeParams, SessionSubscribeResult, TurnStart, TurnStartParams,
};
use ac_protocol::model::{ContentBlock, Item, ItemBody, Request, Resolution, Session};
use ac_protocol::{AgentId, RequestId, SessionId, TurnId};
use ac_server::testing::{TestClient, TestServer};
use serde_json::Value;

pub fn text(t: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::text(t)]
}

pub async fn create(ts: &TestServer, c: &mut TestClient, agent: &str) -> Session {
    c.call::<SessionCreate>(SessionCreateParams {
        project_id: ts.project.id.clone(),
        agent_id: AgentId::from(agent),
        workspace: None,
        config: None,
        title: Some("test".into()),
        idempotency_key: None,
    })
    .await
    .unwrap()
    .session
}

pub async fn subscribe(
    c: &mut TestClient,
    sid: &SessionId,
    after_seq: Option<u64>,
) -> SessionSubscribeResult {
    c.call::<SessionSubscribe>(SessionSubscribeParams {
        session_id: sid.clone(),
        after_seq,
        window: None,
    })
    .await
    .unwrap()
}

pub async fn start(c: &mut TestClient, sid: &SessionId, prompt: &str) -> TurnId {
    c.call::<TurnStart>(TurnStartParams {
        session_id: sid.clone(),
        input: text(prompt),
        idempotency_key: None,
    })
    .await
    .unwrap()
    .turn_id
}

/// Starts a turn and collects its events up to `turn.completed`.
pub async fn run_turn(c: &mut TestClient, sid: &SessionId, prompt: &str) -> Vec<Event> {
    start(c, sid, prompt).await;
    c.until("turn.completed").await.unwrap()
}

pub async fn respond(
    c: &mut TestClient,
    sid: &SessionId,
    rid: &RequestId,
    resolution: Resolution,
) -> Result<Request, ac_server::testing::TestError> {
    c.call::<RequestRespond>(RequestRespondParams {
        session_id: sid.clone(),
        request_id: rid.clone(),
        resolution,
        idempotency_key: None,
    })
    .await
    .map(|r| r.request)
}

pub fn types(events: &[Event]) -> Vec<&str> {
    events.iter().map(Event::event_type).collect()
}

/// Durable events have consecutive seqs.
pub fn assert_gapless(events: &[Event]) {
    let seqs: Vec<u64> = events.iter().filter_map(|e| e.seq).collect();
    for w in seqs.windows(2) {
        assert_eq!(w[1], w[0] + 1, "seq gap in {seqs:?}");
    }
}

pub fn completed_items(events: &[Event]) -> Vec<Item> {
    events
        .iter()
        .filter_map(|e| match &e.payload {
            EventPayload::ItemCompleted(d) => Some(d.item.clone()),
            _ => None,
        })
        .collect()
}

pub fn agent_texts(events: &[Event]) -> Vec<String> {
    completed_items(events)
        .into_iter()
        .filter_map(|i| match i.body {
            ItemBody::AgentMessage(m) => Some(m.text),
            _ => None,
        })
        .collect()
}

pub fn opened_request(events: &[Event]) -> Option<Request> {
    events.iter().find_map(|e| match &e.payload {
        EventPayload::RequestOpened(d) => Some(d.request.clone()),
        _ => None,
    })
}

pub fn turn_completed(events: &[Event]) -> ac_protocol::model::Turn {
    events
        .iter()
        .find_map(|e| match &e.payload {
            EventPayload::TurnCompleted(d) => Some(d.turn.clone()),
            _ => None,
        })
        .expect("turn.completed")
}

pub fn json(v: Value) -> Value {
    v
}
pub mod git;
pub mod wrap;
