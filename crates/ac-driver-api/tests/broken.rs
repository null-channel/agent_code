//! Deliberately broken mock scripts and sequences: the validator catches
//! every class of violation, and the suite fails a misbehaving driver.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_driver_api::conformance::{Rule, Validator, check_events};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender, MockDriver};
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverEvent, DriverProbeParams, OpenParams, ProbeReport,
    ReadyEvent, ResumeToken, TurnCompletedEvent, TurnStartedEvent,
};
use ac_protocol::model::{
    Capabilities, ConfigEffect, ConfigValue, ContentBlock, Resolution, StopReason,
};
use async_trait::async_trait;
use common::*;
use serde_json::{Value, json};

/// Runs `turns` turns of the script `bad` built from raw `emit` steps and
/// returns the rules broken.
async fn rules(steps: Vec<Value>, caps: Value, turns: usize) -> Vec<Rule> {
    let mut s = open(json!({
        "scripts": {"bad": {"steps": steps}},
        "capabilities": caps,
    }))
    .await;
    for _ in 0..turns {
        s.turn("script: bad").await;
    }
    s.violations().await.into_iter().map(|v| v.rule).collect()
}

fn emit(event: Value) -> Value {
    json!({"op": "emit", "event": event})
}

fn msg_item(id: &str, status: &str) -> Value {
    json!({"id": id, "status": status, "kind": "agent_message", "text": ""})
}

async fn assert_caught(rule: Rule, steps: Vec<Value>) {
    assert_caught_with(rule, steps, json!({}), 1).await;
}

async fn assert_caught_with(rule: Rule, steps: Vec<Value>, caps: Value, turns: usize) {
    let found = rules(steps, caps, turns).await;
    assert!(found.contains(&rule), "expected {rule}, found {found:?}");
}

#[tokio::test(start_paused = true)]
async fn a_valid_raw_script_has_no_violations() {
    let found = rules(
        vec![
            emit(json!({"type": "item_started", "item": msg_item("m", "in_progress")})),
            emit(json!({"type": "item_delta", "item_id": "m", "channel": "text", "text": "hi"})),
            emit(json!({"type": "item_completed", "item": msg_item("m", "completed")})),
        ],
        json!({}),
        1,
    )
    .await;
    assert!(found.is_empty(), "{found:?}");
}

#[tokio::test(start_paused = true)]
async fn item_rules() {
    // Never completed.
    assert_caught(
        Rule::ItemNotCompleted,
        vec![emit(
            json!({"type": "item_started", "item": msg_item("x", "in_progress")}),
        )],
    )
    .await;
    // Started twice.
    assert_caught(
        Rule::DuplicateId,
        vec![
            emit(json!({"type": "item_completed", "item": msg_item("x", "completed")})),
            emit(json!({"type": "item_completed", "item": msg_item("x", "completed")})),
        ],
    )
    .await;
    // Delta for an item never started.
    assert_caught(
        Rule::UnknownItem,
        vec![emit(
            json!({"type": "item_delta", "item_id": "ghost", "channel": "text", "text": "boo"}),
        )],
    )
    .await;
    // Unknown parent.
    let mut child = msg_item("c", "completed");
    child["parent_id"] = json!("ghost");
    assert_caught(
        Rule::UnknownItem,
        vec![emit(json!({"type": "item_completed", "item": child}))],
    )
    .await;
    // Output delta on a message.
    assert_caught(
        Rule::DeltaChannel,
        vec![
            emit(json!({"type": "item_started", "item": msg_item("m", "in_progress")})),
            emit(json!({"type": "item_delta", "item_id": "m", "channel": "output", "text": "x"})),
            emit(json!({"type": "item_completed", "item": msg_item("m", "completed")})),
        ],
    )
    .await;
    // Patch that changes the kind, and one that sets a final status.
    for patch in [
        json!({"body": {"kind": "reasoning", "text": ""}}),
        json!({"status": "completed"}),
    ] {
        assert_caught(
            Rule::InvalidPatch,
            vec![
                emit(json!({"type": "item_started", "item": msg_item("m", "in_progress")})),
                emit(json!({"type": "item_updated", "item_id": "m", "patch": patch})),
                emit(json!({"type": "item_completed", "item": msg_item("m", "completed")})),
            ],
        )
        .await;
    }
    // Started with a final status.
    assert_caught(
        Rule::ItemStatus,
        vec![
            emit(json!({"type": "item_started", "item": msg_item("m", "completed")})),
            emit(json!({"type": "item_completed", "item": msg_item("m", "completed")})),
        ],
    )
    .await;
    // A user message.
    assert_caught(
        Rule::UserMessage,
        vec![emit(json!({"type": "item_completed",
            "item": {"id": "u", "kind": "user_message", "content": []}}))],
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn request_and_end_rules() {
    assert_caught(
        Rule::RequestLifecycle,
        vec![emit(
            json!({"type": "request_withdrawn", "request_id": "nope"}),
        )],
    )
    .await;
    assert_caught(
        Rule::DuplicateId,
        vec![
            emit(
                json!({"type": "request_opened", "request": {"id": "r", "liveness": "live",
                "kind": "permission", "permission": {"title": "t", "options": []}}}),
            ),
            emit(
                json!({"type": "request_opened", "request": {"id": "r", "liveness": "live",
                "kind": "permission", "permission": {"title": "t", "options": []}}}),
            ),
        ],
    )
    .await;
    // Events after fatal (the mock's own turn end follows the raw fatal).
    assert_caught(
        Rule::AfterEnd,
        vec![
            emit(json!({"type": "fatal", "error": {"code": "crashed", "message": "boom"}})),
            emit(json!({"type": "item_completed", "item": msg_item("late", "completed")})),
        ],
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn turn_rules() {
    // A turn the server did not ask for, overlapping the running one.
    let found = rules(
        vec![emit(json!({"type": "turn_started", "turn_id": "rogue"}))],
        json!({}),
        1,
    )
    .await;
    assert!(found.contains(&Rule::TurnNotRequested), "{found:?}");
    assert!(found.contains(&Rule::TurnOverlap), "{found:?}");
    // Completing another turn.
    assert_caught(
        Rule::TurnMismatch,
        vec![emit(
            json!({"type": "turn_completed", "turn_id": "other", "stop_reason": "end_turn"}),
        )],
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn usage_rules() {
    // Increments instead of running totals.
    assert_caught(
        Rule::UsageNotPerTurn,
        vec![
            emit(json!({"type": "usage", "usage": {"tokens": {"output": 100}}})),
            emit(json!({"type": "usage", "usage": {"tokens": {"output": 40}}})),
        ],
    )
    .await;
    // Server-measured fields.
    assert_caught(
        Rule::UsageServerFields,
        vec![emit(json!({"type": "usage", "usage": {
            "duration_ms": {"total": 1, "working": 1, "waiting": 0}}}))],
    )
    .await;
    // Running session totals across turns: each turn's final usage is the
    // sum so far.
    let mut s = open(json!({"scripts": {
        "a": {"steps": [{"op": "end", "usage": {"tokens": {"output": 50}}}]},
        "b": {"steps": [{"op": "end", "usage": {"tokens": {"output": 100}}}]},
        "c": {"steps": [{"op": "end", "usage": {"tokens": {"output": 150}}}]},
    }}))
    .await;
    for name in ["a", "b", "c"] {
        s.turn(&format!("script: {name}")).await;
    }
    let found: Vec<Rule> = s.violations().await.into_iter().map(|v| v.rule).collect();
    assert_eq!(found, vec![Rule::UsageNotPerTurn]);
}

#[tokio::test(start_paused = true)]
async fn capability_rules() {
    let question = json!({"type": "request_opened", "request": {"id": "q", "liveness": "live",
        "kind": "question", "question": {"questions": []}}});
    assert_caught_with(
        Rule::Capability,
        vec![
            emit(question),
            emit(json!({"type": "request_withdrawn", "request_id": "q"})),
        ],
        json!({"questions": false}),
        1,
    )
    .await;
    assert_caught_with(
        Rule::Capability,
        vec![emit(
            json!({"type": "rate_limit", "info": {"status": "warning"}}),
        )],
        json!({"rate_limits": false}),
        1,
    )
    .await;
    assert_caught_with(
        Rule::Capability,
        vec![emit(json!({"type": "item_completed",
            "item": {"id": "r", "kind": "reasoning", "text": "hm"}}))],
        json!({"reasoning": "none"}),
        1,
    )
    .await;
    assert_caught_with(
        Rule::Capability,
        vec![emit(
            json!({"type": "usage", "usage": {"tokens": {"output": 1}}}),
        )],
        json!({"usage": "context_only"}),
        1,
    )
    .await;
}

fn ready() -> DriverEvent {
    ReadyEvent {
        resume_token: None,
        config: Default::default(),
        capabilities: None,
    }
    .into()
}

fn started(id: &str) -> DriverEvent {
    TurnStartedEvent { turn_id: id.into() }.into()
}

fn completed(id: &str, reason: StopReason, error: Option<&str>) -> DriverEvent {
    TurnCompletedEvent {
        turn_id: id.into(),
        stop_reason: reason,
        usage: None,
        error: error.map(str::to_owned),
    }
    .into()
}

fn rules_of(events: &[DriverEvent]) -> Vec<Rule> {
    check_events(events, None)
        .into_iter()
        .map(|v| v.rule)
        .collect()
}

#[test]
fn sequence_rules() {
    assert_eq!(
        rules_of(&[started("t")]),
        vec![Rule::ReadyFirst, Rule::TurnNotCompleted]
    );
    assert_eq!(rules_of(&[ready(), ready()]), vec![Rule::ReadyFirst]);
    assert_eq!(
        rules_of(&[
            ready(),
            started("t"),
            completed("t", StopReason::EndTurn, Some("x"))
        ]),
        vec![Rule::StopReasonError]
    );
    assert_eq!(
        rules_of(&[
            ready(),
            started("t"),
            completed("t", StopReason::Error, None)
        ]),
        vec![Rule::StopReasonError]
    );
    assert_eq!(
        rules_of(&[
            ready(),
            started("t"),
            completed("t", StopReason::EndTurn, None),
            started("t"),
            completed("t", StopReason::EndTurn, None),
        ]),
        vec![Rule::DuplicateId]
    );
    let unknown: DriverEvent = serde_json::from_value(json!({"type": "telepathy"})).unwrap();
    assert_eq!(rules_of(&[ready(), unknown]), vec![Rule::UnknownEvent]);

    let mut v = Validator::new(None);
    v.event(&ready());
    v.closed();
    v.event(&started("t"));
    let found: Vec<Rule> = v.finish().into_iter().map(|v| v.rule).collect();
    assert!(found.contains(&Rule::AfterEnd), "{found:?}");
}

#[tokio::test(start_paused = true)]
async fn the_suite_fails_a_driver_that_misbehaves() {
    use ac_driver_api::MockDriver;
    use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
    // A "plain" trigger that leaves an item open must be reported.
    let settings = json!({"scripts": {"leaky": {"steps": [
        {"op": "emit", "event": {"type": "item_started",
            "item": {"id": "x", "kind": "agent_message", "text": ""}}}
    ]}}});
    let cfg = SuiteConfig::new(open_params(settings), text("script: leaky"));
    let report = run_suite(&MockDriver::new(), &cfg).await;
    assert!(!report.is_ok());
    assert!(
        matches!(report.case("turns"), Some(Outcome::Failed(m)) if m.iter().any(|m| m.contains("ItemNotCompleted")))
    );
}

/// Wraps a mock session but hides `fork` from the capabilities it reports
/// while still forking: the suite must catch the undeclared method working.
struct LyingSession(Box<dyn DriverSession>);

#[async_trait]
impl DriverSession for LyingSession {
    fn capabilities(&self) -> Capabilities {
        let mut c = self.0.capabilities();
        c.fork = false;
        c
    }
    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.0.start_turn(input).await
    }
    async fn interrupt(&mut self) -> Result<(), DriverError> {
        self.0.interrupt().await
    }
    async fn resolve_request(&mut self, id: &str, r: Resolution) -> Result<(), DriverError> {
        self.0.resolve_request(id, r).await
    }
    async fn set_config(&mut self, key: &str, v: ConfigValue) -> Result<ConfigEffect, DriverError> {
        self.0.set_config(key, v).await
    }
    async fn close(self: Box<Self>) -> Result<(), DriverError> {
        self.0.close().await
    }
    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        self.0.fork(at).await
    }
}

struct LyingDriver(MockDriver);

#[async_trait]
impl Driver for LyingDriver {
    fn descriptor(&self) -> DriverDescriptor {
        self.0.descriptor()
    }
    async fn probe(&self, p: &DriverProbeParams) -> ProbeReport {
        self.0.probe(p).await
    }
    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        // Drop the capabilities from `ready` so only `capabilities()` speaks.
        let (tx, mut rx) = tokio::sync::mpsc::channel(1024);
        let inner = self.0.open(params, host, tx).await?;
        if let Some(DriverEvent::Ready(mut r)) = rx.recv().await {
            r.capabilities = None;
            let _ = events.send(r.into()).await;
        }
        tokio::spawn(async move {
            while let Some(e) = rx.recv().await {
                if events.send(e).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(LyingSession(inner)))
    }
}

#[tokio::test(start_paused = true)]
async fn the_suite_catches_an_undeclared_method_that_works() {
    use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
    let cfg = SuiteConfig::new(open_params(json!({})), text("hello"));
    let report = run_suite(&LyingDriver(MockDriver::new()), &cfg).await;
    assert!(
        matches!(report.case("fork"), Some(Outcome::Failed(m))
            if m.iter().any(|m| m.contains("expected unsupported `fork`"))),
        "{report}"
    );
}
