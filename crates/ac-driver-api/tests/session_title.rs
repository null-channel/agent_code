//! `session_title`: the mock names a session only when a script says so,
//! the emitter sends a title at most once and never an empty one, and the
//! validator catches drivers that break those rules.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::conformance::{Rule, check_events};
use ac_driver_api::{EmitError, EventEmitter};
use ac_protocol::driver::{DriverEvent, ReadyEvent, SessionTitleEvent};
use ac_protocol::model::{
    Capabilities, Durations, ModelUsage, StopReason, TokenUsage, Usage, UsageDetail,
};
use common::*;
use serde_json::json;
use tokio::sync::mpsc;

fn titles(events: &[DriverEvent]) -> Vec<SessionTitleEvent> {
    events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::SessionTitle(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn script(steps: serde_json::Value) -> String {
    format!("script-json: {}", json!({ "steps": steps }))
}

#[tokio::test(start_paused = true)]
async fn the_mock_names_a_session_only_when_scripted() {
    let mut s = open_default().await;
    let events = s.turn("hello").await;
    assert!(titles(&events).is_empty());
    let events = s.turn("script: usage").await;
    assert!(titles(&events).is_empty());
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn a_scripted_title_is_sent_with_its_usage() {
    let mut s = open(json!({"scripts": {"named": {"steps": [
        {"op": "session_title", "title": "About {prompt}",
         "usage": {"tokens": {"input": 12, "output": 4}}},
        {"op": "message", "text": "ok"},
    ]}}}))
    .await;
    let events = s.turn("script: named\nthe parser").await;
    let t = titles(&events);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].title, "About the parser");
    let tokens = t[0].usage.as_ref().unwrap().tokens.as_ref().unwrap();
    assert_eq!((tokens.input, tokens.output), (Some(12), Some(4)));
    assert_eq!(turn_end(&events).unwrap().stop_reason, StopReason::EndTurn);
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn a_title_without_usage_has_none() {
    let mut s = open_default().await;
    let events = s
        .turn(&script(json!([{"op": "session_title", "title": "Plain"}])))
        .await;
    assert_eq!(
        titles(&events),
        vec![SessionTitleEvent {
            title: "Plain".into(),
            usage: None
        }]
    );
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn title_usage_is_trimmed_to_the_capabilities() {
    let mut s = open(json!({"capabilities": {"usage": "none", "cost": "none"}})).await;
    let events = s
        .turn(&script(json!([{"op": "session_title", "title": "T",
            "usage": {"tokens": {"input": 1}, "cost": {"amount": 0.1, "currency": "USD", "source": "reported"}}}])))
        .await;
    // Nothing the capabilities allow is left, so the title carries none.
    assert_eq!(titles(&events)[0].usage, None);
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn a_second_title_or_an_empty_one_fails_the_turn() {
    let mut s = open_default().await;
    let events = s
        .turn(&script(json!([{"op": "session_title", "title": "First"}])))
        .await;
    assert_eq!(titles(&events).len(), 1);
    let events = s
        .turn(&script(json!([{"op": "session_title", "title": "Second"}])))
        .await;
    assert!(titles(&events).is_empty());
    assert_eq!(turn_end(&events).unwrap().stop_reason, StopReason::Error);
    s.assert_valid().await;

    let mut s = open_default().await;
    let events = s
        .turn(&script(json!([{"op": "session_title", "title": "  "}])))
        .await;
    assert!(titles(&events).is_empty());
    assert_eq!(turn_end(&events).unwrap().stop_reason, StopReason::Error);
    s.assert_valid().await;
}

#[tokio::test]
async fn the_emitter_refuses_an_empty_or_second_title() {
    let (tx, mut rx) = mpsc::channel(16);
    let emitter = EventEmitter::new(tx);
    emitter.ready(ready_event()).await.unwrap();
    assert!(matches!(
        emitter.session_title(String::new(), None).await,
        Err(EmitError::Invalid(_))
    ));
    emitter.session_title("Named".into(), None).await.unwrap();
    assert!(matches!(
        emitter.session_title("Again".into(), None).await,
        Err(EmitError::Invalid(_))
    ));
    drop(emitter);
    let mut sent = Vec::new();
    while let Some(e) = rx.recv().await {
        sent.push(e);
    }
    assert_eq!(titles(&sent).len(), 1);
}

fn ready_event() -> ReadyEvent {
    ReadyEvent {
        resume_token: None,
        config: Default::default(),
        capabilities: None,
    }
}

fn ready() -> DriverEvent {
    ready_event().into()
}

fn title(t: &str, usage: Option<Usage>) -> DriverEvent {
    SessionTitleEvent {
        title: t.into(),
        usage,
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
fn the_validator_checks_titles() {
    assert!(rules_of(&[ready(), title("Named", None)]).is_empty());
    assert_eq!(
        rules_of(&[ready(), title(" ", None)]),
        vec![Rule::SessionTitle]
    );
    assert_eq!(
        rules_of(&[ready(), title("One", None), title("Two", None)]),
        vec![Rule::SessionTitle]
    );
    let measured = Usage {
        duration_ms: Some(Durations::default()),
        tokens: Some(TokenUsage {
            input: Some(1),
            ..TokenUsage::default()
        }),
        ..Usage::default()
    };
    assert_eq!(
        rules_of(&[ready(), title("T", Some(measured))]),
        vec![Rule::UsageServerFields]
    );
}

/// A `ready` whose session reports usage per turn, not per model.
fn ready_per_turn() -> DriverEvent {
    ReadyEvent {
        capabilities: Some(Capabilities {
            usage: UsageDetail::PerTurn,
            ..Capabilities::default()
        }),
        ..ready_event()
    }
    .into()
}

fn model_usage(model: &str) -> ModelUsage {
    ModelUsage {
        model: model.into(),
        tokens: Some(TokenUsage {
            input: Some(5),
            ..TokenUsage::default()
        }),
        cost: None,
    }
}

#[test]
fn a_title_may_name_the_one_model_that_made_it() {
    let tokens = Some(TokenUsage {
        input: Some(5),
        ..TokenUsage::default()
    });
    // One entry: allowed without `usage: per_model`, because the server
    // prices the title's row by the model that made it.
    let one = Usage {
        tokens: tokens.clone(),
        models: vec![model_usage("small")],
        ..Usage::default()
    };
    assert!(rules_of(&[ready_per_turn(), title("T", Some(one))]).is_empty());
    // Two entries are per-model usage, which this session does not declare.
    let two = Usage {
        tokens,
        models: vec![model_usage("small"), model_usage("large")],
        ..Usage::default()
    };
    assert_eq!(
        rules_of(&[ready_per_turn(), title("T", Some(two))]),
        vec![Rule::Capability]
    );
    // A model named without any tokens says nothing that could be priced.
    let bare = Usage {
        models: vec![model_usage("small")],
        ..Usage::default()
    };
    assert_eq!(
        rules_of(&[ready_per_turn(), title("T", Some(bare))]),
        vec![Rule::Capability]
    );
}

#[tokio::test(start_paused = true)]
async fn the_mock_keeps_the_one_model_of_a_title_under_per_turn_usage() {
    let mut s = open(json!({"capabilities": {"usage": "per_turn"}})).await;
    let events = s
        .turn(&script(json!([{"op": "session_title", "title": "T",
            "usage": {"tokens": {"input": 5}, "models": [{"model": "small", "tokens": {"input": 5}}]}}])))
        .await;
    let usage = titles(&events)[0].usage.clone().unwrap();
    assert_eq!(usage.models.len(), 1);
    assert_eq!(usage.models[0].model, "small");
    s.assert_valid().await;
}
