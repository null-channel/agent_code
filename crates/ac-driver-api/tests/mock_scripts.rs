//! Every built-in mock script produces a valid event sequence and the
//! behaviour its name promises.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::mock::library;
use ac_protocol::driver::{DriverError, DriverEvent};
use ac_protocol::model::{
    Answer, AnswersResolution, ConfigValue, ItemBody, ItemStatus, OptionResolution, PermissionMode,
    RequestBody, Resolution, StopReason, ToolContent,
};
use common::*;
use serde_json::json;

/// Runs a script to its end, answering requests and interrupting waits.
async fn run_script(s: &mut Session, name: &str) -> Vec<DriverEvent> {
    let from = s.events.len();
    s.start(text(&format!("script: {name}\nhello"))).await;
    loop {
        let e = s.next().await;
        match &e {
            DriverEvent::RequestOpened(r) => {
                let res = match &r.request.body {
                    RequestBody::Permission(p) => Resolution::Option(OptionResolution {
                        option_id: p.permission.options[0].id.clone(),
                        note: None,
                    }),
                    _ => Resolution::Answers(AnswersResolution::default()),
                };
                s.resolve(&r.request.id.clone(), res).await;
            }
            DriverEvent::ItemDelta(_) if name == "interrupt" => {
                s.s().interrupt().await.unwrap();
            }
            DriverEvent::TurnCompleted(_) | DriverEvent::Fatal(_) => break,
            _ => {}
        }
    }
    s.events[from..].to_vec()
}

#[tokio::test(start_paused = true)]
async fn every_builtin_script_is_valid() {
    for name in library::names() {
        let mut s = open_default().await;
        let events = run_script(&mut s, name).await;
        let v = s.violations().await;
        assert!(v.is_empty(), "script `{name}`: {v:#?}");
        assert!(!events.is_empty(), "script `{name}` emitted nothing");
    }
}

#[tokio::test(start_paused = true)]
async fn a_prompt_without_a_script_gets_the_echo() {
    let mut s = open_default().await;
    let events = s.turn("hello there").await;
    assert_eq!(messages(&events), vec!["You said: hello there".to_owned()]);
    let end = turn_end(&events).unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(end.usage.unwrap().tokens.is_some());
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn the_agent_settings_name_the_default_script() {
    let mut s = open(json!({"script": "history"})).await;
    s.turn("first").await;
    let events = s.turn("second").await;
    assert_eq!(
        messages(&events),
        vec!["Conversation so far:\n1. first".to_owned()]
    );
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn custom_and_inline_scripts_run() {
    let mut s =
        open(json!({"scripts": {"hi": {"steps": [{"op": "message", "text": "custom {prompt}"}]}}}))
            .await;
    let events = s.turn("script: hi\nworld").await;
    assert_eq!(messages(&events), vec!["custom world".to_owned()]);
    let events = s
        .turn(r#"script-json: {"steps": [{"op": "message", "text": "inline"}, {"op": "end", "stop_reason": "refusal"}]}"#)
        .await;
    assert_eq!(messages(&events), vec!["inline".to_owned()]);
    assert_eq!(turn_end(&events).unwrap().stop_reason, StopReason::Refusal);
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn an_unknown_script_fails_the_turn() {
    let mut s = open_default().await;
    let events = s.turn("script: nope").await;
    let end = turn_end(&events).unwrap();
    assert_eq!(end.stop_reason, StopReason::Error);
    assert!(end.error.unwrap().contains("unknown mock script `nope`"));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn permission_allow_and_deny_paths() {
    let mut s = open_default().await;
    s.start(text("script: permission")).await;
    let DriverEvent::RequestOpened(r) = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await
    else {
        unreachable!()
    };
    // An option the request does not offer is refused.
    let bad = s
        .s()
        .resolve_request(
            &r.request.id,
            Resolution::Option(OptionResolution {
                option_id: "nope".into(),
                note: None,
            }),
        )
        .await;
    assert!(matches!(bad, Err(DriverError::InvalidParams { .. })));
    let allow = Resolution::Option(OptionResolution {
        option_id: "allow".into(),
        note: None,
    });
    s.resolve(&r.request.id, allow).await;
    let from = s.events.len();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    let events = s.events[from..].to_vec();
    assert!(messages(&events).contains(&"Done: removed `build/`.".to_owned()));
    let done = events.iter().find_map(|e| match e {
        DriverEvent::ItemCompleted(c) => match &c.item.body {
            ItemBody::ToolCall(t) => Some(t.content.clone()),
            _ => None,
        },
        _ => None,
    });
    assert!(matches!(
        &done.unwrap()[0],
        ToolContent::Terminal(t) if t.output == "removed build/\n" && t.exit_code == Some(0)
    ));

    s.start(text("script: permission")).await;
    let DriverEvent::RequestOpened(r) = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await
    else {
        unreachable!()
    };
    let deny = Resolution::Option(OptionResolution {
        option_id: "deny".into(),
        note: Some("not now".into()),
    });
    s.resolve(&r.request.id, deny).await;
    let from = s.events.len();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    let events = s.events[from..].to_vec();
    assert!(
        messages(&events)
            .contains(&"Permission denied (deny (not now)); I did not run the command.".to_owned())
    );
    assert!(events.iter().any(|e| matches!(e,
        DriverEvent::ItemCompleted(c) if c.item.status == ItemStatus::Cancelled)));
    // Resolving again: the request is gone.
    let again = s
        .s()
        .resolve_request(&r.request.id, Resolution::Declined(Default::default()))
        .await;
    assert!(matches!(again, Err(DriverError::NotFound { .. })));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn question_answers_are_echoed() {
    let mut s = open_default().await;
    s.start(text("script: question")).await;
    let DriverEvent::RequestOpened(r) = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await
    else {
        unreachable!()
    };
    let mut answers = AnswersResolution::default();
    answers.answers.insert(
        "branch".into(),
        Answer {
            option_ids: vec!["dev".into()],
            text: None,
        },
    );
    answers.answers.insert(
        "note".into(),
        Answer {
            option_ids: vec![],
            text: Some("thanks".into()),
        },
    );
    s.resolve(&r.request.id, Resolution::Answers(answers)).await;
    let from = s.events.len();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(
        messages(&s.events[from..]),
        vec!["You answered: branch=dev, note=thanks".to_owned()]
    );
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn interrupt_withdraws_requests_and_cancels_items() {
    let mut s = open_default().await;
    s.start(text("script: permission")).await;
    let DriverEvent::RequestOpened(r) = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await
    else {
        unreachable!()
    };
    s.s().interrupt().await.unwrap();
    let from = s.events.len();
    let end = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert!(
        matches!(end, DriverEvent::TurnCompleted(t) if t.stop_reason == StopReason::Interrupted)
    );
    let events = &s.events[from..];
    assert!(events.iter().any(|e| matches!(e,
        DriverEvent::RequestWithdrawn(w) if w.request_id == r.request.id)));
    assert!(events.iter().any(|e| matches!(e,
        DriverEvent::ItemCompleted(c) if c.item.status == ItemStatus::Cancelled)));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn fatal_kills_the_session() {
    let mut s = open_default().await;
    let events = s.turn("script: fatal").await;
    assert!(matches!(events.last(), Some(DriverEvent::Fatal(_))));
    let r = s.s().start_turn(text("again")).await;
    assert!(matches!(r, Err(DriverError::Crashed { .. })));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn the_harness_can_change_config_by_itself() {
    let mut s = open_default().await;
    let events = s.turn("script: config_change").await;
    let changed = events.iter().find_map(|e| match e {
        DriverEvent::ConfigChanged(c) => Some(c.config.clone()),
        _ => None,
    });
    assert_eq!(changed.unwrap().model.as_deref(), Some("mock-large"));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn usage_reports_per_model_figures_and_cost() {
    let mut s = open_default().await;
    let events = s.turn("script: usage").await;
    let usage = turn_end(&events).unwrap().usage.unwrap();
    assert_eq!(usage.models.len(), 2);
    assert!(usage.cost.is_some());
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, DriverEvent::Usage(_)))
            .count(),
        2
    );
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn usage_is_trimmed_to_the_capabilities() {
    let mut s = open(json!({"capabilities": {"usage": "per_turn", "cost": "none"}})).await;
    let events = s.turn("script: usage").await;
    let usage = turn_end(&events).unwrap().usage.unwrap();
    assert!(usage.models.is_empty());
    assert!(usage.cost.is_none());
    assert!(usage.tokens.is_some());
    s.assert_valid().await;

    let mut s = open(json!({"capabilities": {"usage": "none", "cost": "none"}})).await;
    let events = s.turn("hi").await;
    assert!(turn_end(&events).unwrap().usage.is_none());
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn scripts_needing_an_undeclared_capability_fail_honestly() {
    let mut s = open(json!({"capabilities": {"questions": false, "plan": false}})).await;
    for name in ["question", "plan"] {
        let events = s.turn(&format!("script: {name}")).await;
        let end = turn_end(&events).unwrap();
        assert_eq!(end.stop_reason, StopReason::Error);
        assert!(end.error.unwrap().contains("capability"), "{name}");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, DriverEvent::RequestOpened(_)))
        );
    }
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn the_slow_stream_takes_virtual_time_only() {
    let mut s = open_default().await;
    let started = tokio::time::Instant::now();
    let events = s.turn("script: slow").await;
    let deltas = events
        .iter()
        .filter(|e| matches!(e, DriverEvent::ItemDelta(_)))
        .count();
    assert!(deltas > 40, "{deltas}");
    assert!(started.elapsed() >= std::time::Duration::from_secs(10));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn set_config_answers_with_its_effect() {
    let mut s = open(json!({"config_effects": {"verbose": "restart_required"}})).await;
    let model = s
        .s()
        .set_config("model", "mock-large".into())
        .await
        .unwrap();
    assert_eq!(model, ac_protocol::model::ConfigEffect::NextTurn);
    let verbose = s
        .s()
        .set_config("verbose", ConfigValue::Bool(true))
        .await
        .unwrap();
    assert_eq!(verbose, ac_protocol::model::ConfigEffect::RestartRequired);
    let bad = s.s().set_config("model", "gpt-nope".into()).await;
    assert!(matches!(bad, Err(DriverError::InvalidParams { .. })));
    let unknown = s.s().set_config("colour", "red".into()).await;
    assert!(
        matches!(unknown, Err(DriverError::Unsupported { capability }) if capability == "config")
    );
    s.assert_valid().await;

    let mut s = open(json!({"capabilities": {"permission_modes": ["ask", "plan"]}})).await;
    assert!(
        s.s()
            .set_config("permission_mode", "plan".into())
            .await
            .is_ok()
    );
    let r = s
        .s()
        .set_config(
            "permission_mode",
            PermissionMode::FullAccess.as_str().into(),
        )
        .await;
    assert!(
        matches!(r, Err(DriverError::Unsupported { capability }) if capability == "permission_mode")
    );
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn open_errors_and_probe_overrides_come_from_settings() {
    use ac_driver_api::{Driver, MockDriver, NullHost};
    let driver = MockDriver::new();
    let params =
        open_params(json!({"open_error": {"code": "not_authenticated", "message": "sign in"}}));
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let r = driver.open(params, std::sync::Arc::new(NullHost), tx).await;
    assert!(matches!(r, Err(DriverError::NotAuthenticated { .. })));
    assert!(rx.try_recv().is_err(), "no events on a failed open");

    let probe = driver
        .probe(&ac_protocol::driver::DriverProbeParams {
            agent_id: "test".into(),
            agent_settings: open_params(
                json!({"probe": {"installed": false, "message": "missing"}}),
            )
            .agent_settings,
            cwd: None,
        })
        .await;
    assert!(!probe.installed);
    let probe = driver
        .probe(&ac_protocol::driver::DriverProbeParams {
            agent_id: "test".into(),
            agent_settings: Default::default(),
            cwd: None,
        })
        .await;
    assert!(probe.installed && probe.capabilities.is_some() && probe.models.len() == 2);
}
