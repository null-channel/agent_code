//! `session_title` from a driver process reaches the server as
//! `DriverEvent::SessionTitle`, with and without `usage`, passed through
//! untouched like the other events that carry usage (the host checks and
//! trims none of them); and `OpenParams.title` reaches the driver process.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::driver::{DriverEvent, SessionTitleEvent};
use ac_protocol::model::{TokenUsage, Usage};
use common::{Session, driver, open, open_params, open_with, settings};
use serde_json::{Value, json};

fn turn_completed(e: &DriverEvent) -> bool {
    matches!(e, DriverEvent::TurnCompleted(_))
}

fn titles(s: &Session) -> Vec<SessionTitleEvent> {
    s.events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::SessionTitle(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Closes the session and checks the whole event sequence.
async fn close(mut s: Session) {
    s.session.take().unwrap().close().await.unwrap();
    s.validator.closed();
    assert!(s.drain_for(Duration::from_millis(50)).await.is_empty());
    let v = s.validator.finish();
    assert!(v.is_empty(), "{v:?}");
}

/// Runs a turn and waits for the title the fixture sends after it.
async fn titled_turn(s: &mut Session, trigger: &str) -> SessionTitleEvent {
    s.start(trigger).await.unwrap();
    s.until(turn_completed).await;
    match s.until(|e| matches!(e, DriverEvent::SessionTitle(_))).await {
        DriverEvent::SessionTitle(t) => t,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_without_usage_arrives_after_the_turn() {
    let d = driver();
    let mut s = open(&d, settings(&[], json!({}))).await;
    s.next().await; // ready
    let t = titled_turn(&mut s, "title").await;
    assert_eq!(
        t,
        SessionTitleEvent {
            title: "Fixture title".into(),
            usage: None,
        }
    );
    // A later turn brings no second title.
    s.start("hello").await.unwrap();
    s.until(turn_completed).await;
    assert_eq!(titles(&s).len(), 1);
    close(s).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_with_usage_keeps_its_usage() {
    let d = driver();
    let mut s = open(&d, settings(&[], json!({"fixture": {"usage": "per_turn"}}))).await;
    s.next().await; // ready
    let t = titled_turn(&mut s, "title usage").await;
    assert_eq!(t.title, "Fixture title");
    assert_eq!(
        t.usage,
        Some(Usage {
            tokens: Some(TokenUsage {
                input: Some(40),
                output: Some(6),
                ..TokenUsage::default()
            }),
            ..Usage::default()
        })
    );
    close(s).await;
    d.shutdown().await;
}

/// Opens a session with `title`, runs the turn whose message is the title
/// the fixture was opened with, and returns that message.
async fn message_of_open_title(title: Option<&str>) -> String {
    let d = driver();
    let mut params = open_params(settings(&[], json!({})));
    params.title = title.map(str::to_owned);
    let mut s = open_with(&d, params).await;
    s.next().await; // ready
    s.start("open title").await.unwrap();
    let item = match s
        .until(|e| matches!(e, DriverEvent::ItemCompleted(_)))
        .await
    {
        DriverEvent::ItemCompleted(c) => serde_json::to_value(&c.item).unwrap(),
        _ => unreachable!(),
    };
    s.until(turn_completed).await;
    assert!(titles(&s).is_empty());
    close(s).await;
    d.shutdown().await;
    match &item["text"] {
        Value::String(t) => t.clone(),
        other => panic!("no text in {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_open_title_reaches_the_driver_process() {
    assert_eq!(
        message_of_open_title(Some("Refactor the parser")).await,
        "Refactor the parser"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_absent_open_title_stays_absent() {
    assert_eq!(message_of_open_title(None).await, "no title");
}
