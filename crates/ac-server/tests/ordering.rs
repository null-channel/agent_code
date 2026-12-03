//! A request's response reaches the client before any event the request
//! caused: session events and server feed events alike.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::events::EventPayload;
use ac_protocol::model::TurnStatus;
use ac_protocol::{Message, RpcId};
use ac_server::testing::{TestClient, TestServer};
use common::*;
use serde_json::{Value, json};

/// Sends a request and reads the connection in arrival order up to its
/// response. Returns the result and the types of the events that arrived
/// before it.
async fn send_and_watch(c: &mut TestClient, method: &str, params: Value) -> (Value, Vec<String>) {
    // Nothing older is waiting.
    c.poll().unwrap();
    c.take_events();
    let id: RpcId = c.send(method, params).await.unwrap();
    let mut before = Vec::new();
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(3600), c.connection().recv())
            .await
            .expect("a message")
            .expect("the connection is open");
        match msg {
            Message::Response(r) if r.id.as_ref() == Some(&id) => {
                let v = r.outcome.expect("success");
                return (v, before);
            }
            Message::Notification(n) => {
                let t = n.params.as_ref().unwrap()["type"].as_str().unwrap();
                before.push(t.to_owned());
            }
            _ => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn responses_precede_the_events_their_requests_cause() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();

    // session/create: before `session.created` on the feed.
    let (r, before) = send_and_watch(
        &mut c,
        "session/create",
        json!({"project_id": ts.project.id, "agent_id": "mock"}),
    )
    .await;
    assert!(before.is_empty(), "events before the response: {before:?}");
    let sid: ac_protocol::SessionId = serde_json::from_value(r["session"]["id"].clone()).unwrap();
    assert_eq!(
        c.next_event().await.unwrap().event_type(),
        "session.created"
    );
    subscribe(&mut c, &sid, None).await;

    // turn/start: before `turn.started`, the user's item and the status
    // change on the feed.
    let (r, before) = send_and_watch(
        &mut c,
        "turn/start",
        json!({"session_id": sid, "input": [{"type": "text", "text": "script: permission"}]}),
    )
    .await;
    assert!(before.is_empty(), "events before the response: {before:?}");
    assert!(r["turn_id"].is_string());
    let events = c.until("request.opened").await.unwrap();
    assert_eq!(events[0].event_type(), "turn.started");
    let rid = opened_request(&events).unwrap().id;

    // request/respond: before `request.resolved`.
    let (r, before) = send_and_watch(
        &mut c,
        "request/respond",
        json!({
            "session_id": sid,
            "request_id": rid,
            "resolution": {"type": "option", "option_id": "allow"},
        }),
    )
    .await;
    assert!(before.is_empty(), "events before the response: {before:?}");
    assert_eq!(r["request"]["status"], "resolved");
    let events = c.until("turn.completed").await.unwrap();
    assert!(types(&events).contains(&"request.resolved"));

    // turn/interrupt.
    start(&mut c, &sid, "script: interrupt").await;
    c.events_until(|e| matches!(&e.payload, EventPayload::ItemDelta(_)))
        .await
        .unwrap();
    let (r, before) = send_and_watch(&mut c, "turn/interrupt", json!({"session_id": sid})).await;
    assert!(before.is_empty(), "events before the response: {before:?}");
    assert!(r["turn_id"].is_string());
    let events = c.until("turn.completed").await.unwrap();
    assert_eq!(turn_completed(&events).status, TurnStatus::Interrupted);

    // session/update: before `session.updated` and `session.changed`.
    let (_, before) = send_and_watch(
        &mut c,
        "session/update",
        json!({"session_id": sid, "title": "renamed"}),
    )
    .await;
    assert!(before.is_empty(), "events before the response: {before:?}");
    let mut seen = Vec::new();
    while seen.len() < 2 {
        seen.push(c.next_event().await.unwrap().event_type().to_owned());
    }
    seen.sort();
    assert_eq!(seen, vec!["session.changed", "session.updated"]);
}
