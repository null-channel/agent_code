//! Cancellation, an agent that dies mid-prompt, unknown messages, and real
//! processes that are missing or exit at once.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use ac_driver_acp::AcpDriver;
use ac_driver_api::{Driver, NullHost};
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverErrorCode, DriverEvent, DriverProbeParams};
use ac_protocol::model::{ItemBody, StopReason, ToolContent, ToolKind};
use common::{FakeConfig, FakeConnector, messages, open, open_params, text};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

fn stop_of(events: &[DriverEvent]) -> StopReason {
    match events.last() {
        Some(DriverEvent::TurnCompleted(t)) => t.stop_reason.clone(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn interrupt_cancels_and_the_session_goes_on() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    // Interrupt with nothing running is a no-op.
    s.s().interrupt().await.unwrap();
    assert!(c.received("session/cancel").is_empty());

    s.start("long").await;
    s.until(|e| matches!(e, DriverEvent::ItemStarted(_))).await;
    s.s().interrupt().await.unwrap();
    s.s().interrupt().await.unwrap();
    let events = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(stop_of(&events), StopReason::Interrupted);
    assert_eq!(c.received("session/cancel").len(), 1);
    assert_eq!(c.received("session/cancel")[0]["params"]["sessionId"], "s1");

    let events = s.turn("hello").await;
    assert_eq!(messages(&events), vec!["Hello world"]);
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn an_agent_that_ignores_cancel_is_ended_after_the_grace_period() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut params = open_params("/tmp");
    params
        .agent_settings
        .insert("cancel_grace_secs".into(), json!(0.2));
    let mut s = common::open_with(&c, params, Arc::new(NullHost)).await;
    s.start("stubborn").await;
    s.until(|e| matches!(e, DriverEvent::ItemStarted(_))).await;
    s.s().interrupt().await.unwrap();
    let events = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(stop_of(&events), StopReason::Interrupted);
    // The session takes a new turn.
    let events = s.turn("hello").await;
    assert_eq!(stop_of(&events), StopReason::EndTurn);
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn an_agent_that_dies_mid_prompt_is_one_fatal() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    s.start("die").await;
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
    assert!(f.error.message().contains("exit status: 1"), "{}", f.error);
    // Nothing more, and calls say the agent crashed.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(s.rx.try_recv().is_err());
    let r = s.s().start_turn(text("hello")).await;
    assert_eq!(r.unwrap_err().code(), DriverErrorCode::Crashed);
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn unknown_updates_and_methods_are_ignored() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let events = s.turn("unknown").await;
    assert_eq!(stop_of(&events), StopReason::EndTurn);
    assert!(!events.iter().any(|e| matches!(e, DriverEvent::Fatal(_))));
    // The agent's own request to us got method_not_found.
    assert_eq!(messages(&events), vec!["ext:-32601"]);
    // The odd tool kept its known content block and became `other`.
    let tool = events
        .iter()
        .find_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ItemBody::ToolCall(t) => Some(t.clone()),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    assert_eq!(tool.tool.kind, ToolKind::Other);
    assert_eq!(tool.content, vec![ToolContent::text("kept")]);
    let events = s.turn("hello").await;
    assert_eq!(stop_of(&events), StopReason::EndTurn);
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn close_during_a_turn_ends_it_and_stops_the_agent() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    s.start("long").await;
    s.until(|e| matches!(e, DriverEvent::ItemStarted(_))).await;
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
    assert_eq!(c.received("session/close").len(), 1);
}

fn settings(command: Value) -> Map<String, Value> {
    json!({"command": command}).as_object().cloned().unwrap()
}

#[tokio::test]
async fn a_missing_command_is_not_installed() {
    let driver = AcpDriver::new();
    let mut params = open_params("/tmp");
    params.agent_settings = settings(json!(["agentcode-no-such-agent-xyz"]));
    let (tx, mut rx) = mpsc::channel(16);
    let Err(err) = driver.open(params, Arc::new(NullHost), tx).await else {
        panic!("open succeeded");
    };
    assert_eq!(err.code(), DriverErrorCode::NotInstalled);
    assert!(rx.try_recv().is_err());

    let probe = driver
        .probe(&DriverProbeParams {
            agent_id: AgentId::from("x"),
            agent_settings: settings(json!(["agentcode-no-such-agent-xyz"])),
            cwd: None,
        })
        .await;
    assert!(!probe.installed);
    assert!(probe.message.is_some());
}

#[tokio::test]
async fn a_command_that_exits_at_once_fails_open_without_events() {
    let driver = AcpDriver::new();
    let mut params = open_params("/tmp");
    params.agent_settings = settings(json!(["sh", "-c", "echo broken >&2; exit 3"]));
    let (tx, mut rx) = mpsc::channel(16);
    let Err(err) = driver.open(params, Arc::new(NullHost), tx).await else {
        panic!("open succeeded");
    };
    assert_eq!(err.code(), DriverErrorCode::Crashed);
    assert!(err.message().contains("broken"), "{err}");
    assert!(rx.try_recv().is_err());

    let probe = driver
        .probe(&DriverProbeParams {
            agent_id: AgentId::from("x"),
            agent_settings: settings(json!(["sh", "-c", "exit 3"])),
            cwd: None,
        })
        .await;
    assert!(probe.installed);
    assert!(probe.message.unwrap().contains("initialize"));
}

#[tokio::test]
async fn a_missing_command_setting_is_invalid() {
    let driver = AcpDriver::new();
    let mut params = open_params("/tmp");
    params.agent_settings = Map::new();
    let (tx, _rx) = mpsc::channel(16);
    let Err(err) = driver.open(params, Arc::new(NullHost), tx).await else {
        panic!("open succeeded");
    };
    assert_eq!(err.code(), DriverErrorCode::InvalidParams);
}
