//! The status a client sees while a request is open: `waiting` arrives in
//! the same batch as `request.opened`, before it, so a client following
//! the events never holds an open request while showing `running`; and the
//! status goes back to `running` when the request is answered and the turn
//! goes on.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeSet;

use ac_protocol::RequestId;
use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::{OptionResolution, Resolution, SessionStatus, SessionSummary};
use ac_server::testing::{TestClient, TestServer};
use common::*;
use serde_json::json;

/// What a client following the events would show.
#[derive(Debug, Default)]
struct View {
    status: Option<SessionStatus>,
    open: BTreeSet<RequestId>,
}

impl View {
    fn apply(&mut self, e: &Event) {
        match &e.payload {
            EventPayload::SessionUpdated(p) => {
                if let Some(s) = &p.status {
                    self.status = Some(s.clone());
                }
            }
            EventPayload::RequestOpened(d) => {
                self.open.insert(d.request.id.clone());
            }
            EventPayload::RequestResolved(d) => {
                self.open.remove(&d.request.id);
            }
            _ => {}
        }
    }

    /// Never `running` (or `idle`) with a request open.
    fn check(&self, after: &str) {
        if !self.open.is_empty() {
            assert_eq!(
                self.status,
                Some(SessionStatus::Waiting),
                "open requests while {:?} after {after}",
                self.status
            );
        }
    }
}

/// A short label: the type, with the status for status changes.
fn label(e: &Event) -> String {
    match &e.payload {
        EventPayload::SessionUpdated(p) => match &p.status {
            Some(s) => format!("session.updated:{}", s.as_str()),
            None => "session.updated".to_owned(),
        },
        EventPayload::SessionChanged(d) => {
            let s: &SessionSummary = &d.session;
            format!("session.changed:{}", s.status.as_str())
        }
        _ => e.event_type().to_owned(),
    }
}

/// Every event that has arrived, after letting the server run.
async fn drain(c: &mut TestClient) -> Vec<Event> {
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    c.poll().unwrap();
    c.take_events()
}

fn follow(view: &mut View, events: &[Event]) {
    for e in events {
        view.apply(e);
        view.check(&label(e));
    }
}

/// The labels from the first `from` on, without deltas.
fn from(events: &[Event], first: &str) -> Vec<String> {
    let labels: Vec<String> = events
        .iter()
        .map(label)
        .filter(|l| l != "item.delta" && l != "item.updated")
        .collect();
    let at = labels
        .iter()
        .position(|l| l == first)
        .unwrap_or_else(|| panic!("no {first} in {labels:?}"));
    labels[at..].to_vec()
}

#[tokio::test(start_paused = true)]
async fn waiting_comes_with_the_request_and_running_comes_back_after_it() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    c.take_events();
    let mut view = View::default();

    start(&mut c, &s.id, "script: permission").await;
    let mut events = c.until("request.opened").await.unwrap();
    events.extend(drain(&mut c).await);
    follow(&mut view, &events);
    assert_eq!(
        from(&events, "item.started")[1..],
        [
            "item.completed",
            "session.updated:running",
            "session.changed:running",
            "item.started",
            "session.updated:waiting",
            "request.opened",
            "session.changed:waiting",
        ]
    );
    let req = opened_request(&events).unwrap();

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
    follow(&mut view, &events);
    let labels = from(&events, "request.resolved");
    assert_eq!(
        labels[..3],
        [
            "request.resolved",
            "session.updated:running",
            "session.changed:running",
        ]
    );
    assert_eq!(
        labels[labels.len() - 3..],
        [
            "turn.completed",
            "session.updated:idle",
            "session.changed:idle"
        ]
    );
    assert!(view.open.is_empty());
}

#[tokio::test(start_paused = true)]
async fn interrupting_a_turn_waiting_on_a_request_never_shows_running_with_it_open() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    c.take_events();
    let mut view = View::default();

    start(&mut c, &s.id, "script: question").await;
    let events = c.until("request.opened").await.unwrap();
    follow(&mut view, &events);
    assert_eq!(view.status, Some(SessionStatus::Waiting));

    c.request("turn/interrupt", json!({"session_id": s.id}))
        .await
        .unwrap();
    let mut events = c.until("turn.completed").await.unwrap();
    events.extend(drain(&mut c).await);
    follow(&mut view, &events);
    assert!(view.open.is_empty());
    assert_eq!(view.status, Some(SessionStatus::Idle));
}

#[tokio::test(start_paused = true)]
async fn async_questions_signal_attention_but_only_blocking_requests_pause_the_clock() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let script = json!({"steps":[
        {"op":"emit","event":{"type":"request_opened","request":{
            "id":"background", "liveness":"live_async", "kind":"question",
            "question":{"questions":[{"id":"0","text":"Which branch?"}]}
        }}},
        {"op":"sleep","ms":1000},
        {"op":"request","request":{
            "id":"blocking","liveness":"live","kind":"permission",
            "permission":{"title":"Run tests?", "options":[{"id":"no","label":"Deny","kind":"deny"}]}
        }},
        {"op":"sleep","ms":1000},
        {"op":"emit","event":{"type":"request_withdrawn","request_id":"background"}}
    ]});
    start(&mut c, &s.id, &format!("script-json: {script}")).await;
    let mut view = View::default();
    let first = c.until("request.opened").await.unwrap();
    follow(&mut view, &first);
    assert_eq!(view.status, Some(SessionStatus::Waiting));
    assert_eq!(
        opened_request(&first).unwrap().liveness.as_str(),
        "live_async"
    );
    let second = c.until("request.opened").await.unwrap();
    follow(&mut view, &second);
    let blocking = opened_request(&second).unwrap();
    tokio::time::advance(std::time::Duration::from_millis(500)).await;
    respond(
        &mut c,
        &s.id,
        &blocking.id,
        Resolution::Declined(Default::default()),
    )
    .await
    .unwrap();
    let end = c.until("turn.completed").await.unwrap();
    follow(&mut view, &end);
    assert!(view.open.is_empty());
    let duration = turn_completed(&end).usage.duration_ms.unwrap();
    assert!(duration.working >= 2000, "{duration:?}");
    assert!((500..1000).contains(&duration.waiting), "{duration:?}");
}
