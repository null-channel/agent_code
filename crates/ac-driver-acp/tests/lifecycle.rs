//! How a session ends when something goes wrong underneath it: an agent
//! that stops reading, dies with a request open, a server that abandons the
//! session, and an agent with unreadable stderr.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use ac_driver_acp::AcpDriver;
use ac_driver_api::{Driver, NullHost};
use ac_protocol::driver::{DriverErrorCode, DriverEvent, Resolution};
use ac_protocol::model::DeclinedResolution;
use ac_protocol::model::StopReason;
use common::{FakeConfig, FakeConnector, open, open_params};
use serde_json::json;
use tokio::sync::mpsc;

#[tokio::test]
async fn an_agent_that_stops_reading_is_one_fatal_not_a_hung_turn() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let events = s.turn("deaf").await;
    assert!(matches!(
        events.last(),
        Some(DriverEvent::TurnCompleted(t)) if t.stop_reason == StopReason::EndTurn
    ));
    // The next prompt cannot be delivered: the session ends with `fatal`
    // instead of waiting for a response that never comes.
    s.start("hello").await;
    let events = s.until(|e| matches!(e, DriverEvent::Fatal(_))).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::TurnCompleted(_)))
    );
    let DriverEvent::Fatal(f) = events.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(f.error.code(), DriverErrorCode::Crashed);
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn an_agent_that_dies_with_a_request_open_is_one_fatal() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    s.start("permission_die").await;
    let events = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await;
    let DriverEvent::RequestOpened(r) = events.last().unwrap() else {
        unreachable!()
    };
    let request_id = r.request.id.clone();
    let events = s.until(|e| matches!(e, DriverEvent::Fatal(_))).await;
    assert!(events.iter().all(|e| !matches!(
        e,
        DriverEvent::TurnCompleted(_) | DriverEvent::RequestWithdrawn(_)
    )));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(s.rx.try_recv().is_err(), "events after fatal");
    // The request is gone with the agent.
    let r = s
        .s()
        .resolve_request(
            &request_id,
            Resolution::Declined(DeclinedResolution::default()),
        )
        .await;
    assert!(r.is_err());
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn dropping_the_event_channel_stops_an_idle_agent() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    s.start("long").await;
    s.until(|e| matches!(e, DriverEvent::ItemStarted(_))).await;
    // The agent now waits for a cancel and sends nothing; the server drops
    // the receiving end but keeps the session object.
    let session = s.session.take();
    drop(s);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(c.record.lock().unwrap().killed >= 1, "the agent still runs");
    drop(session);
}

#[tokio::test]
async fn stderr_that_is_not_utf8_is_drained_and_kept() {
    let driver = AcpDriver::new();
    let mut params = open_params("/tmp");
    // Invalid UTF-8 first, then more than a pipe buffer: a reader that
    // stops at the bad byte leaves the agent blocked on a full pipe.
    params.agent_settings = json!({
        "command": ["sh", "-c",
            "printf '\\377\\n' >&2; head -c 200000 /dev/zero | tr '\\000' x >&2; echo >&2; echo broken >&2; exit 3"],
        "startup_timeout_secs": 5,
    })
    .as_object()
    .cloned()
    .unwrap();
    let (tx, mut rx) = mpsc::channel(16);
    let Err(err) = driver.open(params, Arc::new(NullHost), tx).await else {
        panic!("open succeeded");
    };
    assert_eq!(err.code(), DriverErrorCode::Crashed, "{err}");
    assert!(err.message().contains("broken"), "{err}");
    assert!(rx.try_recv().is_err());
}
