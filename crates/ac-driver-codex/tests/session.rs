//! Opening, resuming, forking, rewinding, config and probing against the
//! fake app-server, checked through what the fake received.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use ac_driver_api::{Driver, NullHost};
use ac_protocol::AgentId;
use ac_protocol::driver::{
    DriverError, DriverEvent, DriverProbeParams, McpServer, McpSseServer, McpStdioServer,
    ResumeToken,
};
use ac_protocol::model::{Billing, ConfigEffect, ConfigValue, PermissionMode};
use common::{driver, open_params, open_with, text};
use pretty_assertions::assert_eq;
use serde_json::{Map, json};
use tokio::sync::mpsc;

fn ready_token(events: &[DriverEvent]) -> ResumeToken {
    match events.first() {
        Some(DriverEvent::Ready(r)) => r.resume_token.clone().unwrap(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn open_passes_mode_instructions_and_mcp_servers() {
    let (d, world) = driver();
    let mut params = open_params();
    params.config.permission_mode = Some(PermissionMode::Plan);
    params.system_prompt = Some("Be terse.".into());
    params.mcp_servers = vec![
        McpServer::Stdio(McpStdioServer {
            name: "files".into(),
            command: vec!["mcp-files".into(), "--root".into(), "/w".into()],
            env: Default::default(),
            cwd: None,
        }),
        McpServer::Sse(McpSseServer {
            name: "old".into(),
            url: "http://127.0.0.1:9/sse".into(),
            headers: Default::default(),
        }),
    ];
    let mut s = open_with(&d, params).await;
    let start = world.calls("thread/start").pop().unwrap();
    assert_eq!(start["approvalPolicy"], json!("never"));
    assert_eq!(start["sandbox"], json!("read-only"));
    assert_eq!(start["developerInstructions"], json!("Be terse."));
    assert_eq!(start["cwd"], json!("/w"));
    assert_eq!(
        start["config"],
        json!({"mcp_servers": {"files": {"command": "mcp-files", "args": ["--root", "/w"], "env": {}}}})
    );
    let init = world.calls("initialize").pop().unwrap();
    assert_eq!(init["capabilities"]["experimentalApi"], json!(false));
    assert_eq!(world.calls("initialized").len(), 1);

    let DriverEvent::Ready(ready) = &s.events[0] else {
        panic!()
    };
    assert_eq!(ready.config.permission_mode, Some(PermissionMode::Plan));
    assert_eq!(ready.config.model.as_deref(), Some("gpt-5.5-codex"));
    assert_eq!(ready.config.effort.as_deref(), Some("medium"));

    s.turn(text("hello")).await;
    let turn = world.calls("turn/start").pop().unwrap();
    assert_eq!(turn["approvalPolicy"], json!("never"));
    assert_eq!(turn["sandboxPolicy"], json!({"type": "readOnly"}));
    assert_eq!(turn["input"], json!([{"type": "text", "text": "hello"}]));
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn an_unenforced_mode_falls_back_to_ask() {
    let (d, world) = driver();
    let mut params = open_params();
    params.config.permission_mode = Some(PermissionMode::AcceptEdits);
    let s = open_with(&d, params).await;
    let DriverEvent::Ready(ready) = &s.events[0] else {
        panic!()
    };
    assert_eq!(ready.config.permission_mode, Some(PermissionMode::Ask));
    let start = world.calls("thread/start").pop().unwrap();
    assert_eq!(start["approvalPolicy"], json!("untrusted"));
    assert_eq!(start["sandbox"], json!("workspace-write"));
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn capabilities_and_config_come_from_the_catalog() {
    let (d, _world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let caps = s.s().capabilities();
    let model = caps.config.iter().find(|o| o.key == "model").unwrap();
    let ids: Vec<&str> = model
        .choices
        .iter()
        .filter_map(|c| c.value.as_str())
        .collect();
    // Both pages, hidden models left out.
    assert_eq!(ids, ["gpt-5.5-codex", "gpt-5.5-mini"]);
    let effort = caps.config.iter().find(|o| o.key == "effort").unwrap();
    assert_eq!(effort.choices.len(), 3);
    assert_eq!(
        caps.permission_modes,
        vec![
            PermissionMode::Ask,
            PermissionMode::Plan,
            PermissionMode::Auto,
            PermissionMode::FullAccess
        ]
    );
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn set_config_applies_from_the_next_turn() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let r = s.s().set_config("model", "gpt-5.5-mini".into()).await;
    assert_eq!(r.unwrap(), ConfigEffect::NextTurn);
    assert_eq!(
        s.s().set_config("effort", "high".into()).await.unwrap(),
        ConfigEffect::NextTurn
    );
    s.s()
        .set_config("permission_mode", "full_access".into())
        .await
        .unwrap();
    let bad = s.s().set_config("effort", "ludicrous".into()).await;
    assert!(
        matches!(bad, Err(DriverError::InvalidParams { .. })),
        "{bad:?}"
    );
    let bad = s.s().set_config("model", ConfigValue::Bool(true)).await;
    assert!(
        matches!(bad, Err(DriverError::InvalidParams { .. })),
        "{bad:?}"
    );
    let bad = s
        .s()
        .set_config("permission_mode", "accept_edits".into())
        .await;
    assert!(
        matches!(bad, Err(DriverError::Unsupported { ref capability }) if capability == "permission_mode")
    );
    let bad = s.s().set_config("sandbox", "x".into()).await;
    assert!(
        matches!(bad, Err(DriverError::Unsupported { ref capability }) if capability == "config")
    );
    s.turn(text("hello")).await;
    let turn = world.calls("turn/start").pop().unwrap();
    assert_eq!(turn["model"], json!("gpt-5.5-mini"));
    assert_eq!(turn["effort"], json!("high"));
    assert_eq!(turn["approvalPolicy"], json!("never"));
    assert_eq!(turn["sandboxPolicy"], json!({"type": "dangerFullAccess"}));
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn resume_fork_and_rewind_use_thread_methods() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let token = ready_token(&s.events);
    s.turn(text("one")).await;
    let second = match s.turn(text("two")).await.last() {
        Some(DriverEvent::TurnCompleted(t)) => t.turn_id.clone(),
        _ => panic!(),
    };
    let fork = s.s().fork(None).await.unwrap();
    let forked = world.calls("thread/fork").pop().unwrap();
    assert_eq!(forked["lastTurnId"], json!(second));
    assert!(forked.get("excludeTurns").is_none());
    assert_eq!(world.calls("thread/unsubscribe").len(), 1);

    s.s().rewind(&second).await.unwrap();
    let revert = world.calls("thread/revert").pop().unwrap();
    assert_eq!(revert["beforeTurnId"], json!(second));
    let again = s.s().rewind(&second).await;
    assert!(
        matches!(again, Err(DriverError::NotFound { .. })),
        "{again:?}"
    );
    let rewound = s.s().fork(Some(&second)).await;
    assert!(
        matches!(rewound, Err(DriverError::InvalidState { .. })),
        "{rewound:?}"
    );
    assert_eq!(s.finish().await, vec![]);

    // Resuming the original and opening the fork both use thread/resume.
    for t in [token, fork] {
        let mut params = open_params();
        params.resume = Some(t);
        let mut r = open_with(&d, params).await;
        r.turn(text("three")).await;
        assert_eq!(r.finish().await, vec![]);
    }
    let resumed = world.calls("thread/resume");
    assert_eq!(resumed.len(), 2);
    assert!(resumed.iter().all(|p| p.get("excludeTurns").is_none()));
    assert_ne!(resumed[0]["threadId"], resumed[1]["threadId"]);
    assert_eq!(
        world.launches.load(Ordering::SeqCst),
        world.kills.load(Ordering::SeqCst)
    );
}

#[tokio::test]
async fn a_bad_resume_token_fails_without_events() {
    let (d, _world) = driver();
    for token in ["not json", r#"{"codex_thread":"thr-missing"}"#] {
        let mut params = open_params();
        params.resume = Some(ResumeToken(token.into()));
        let (tx, mut rx) = mpsc::channel(16);
        let r = d.open(params, Arc::new(NullHost), tx).await;
        assert!(r.is_err());
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn open_refuses_a_signed_out_codex() {
    let (d, world) = driver();
    *world.account.lock().unwrap() = json!({"account": null, "requiresOpenaiAuth": true});
    let (tx, _rx) = mpsc::channel(16);
    let r = d.open(open_params(), Arc::new(NullHost), tx).await;
    assert!(
        matches!(r, Err(DriverError::NotAuthenticated { .. })),
        "{:?}",
        r.err()
    );
    assert_eq!(world.kills.load(Ordering::SeqCst), 1);
}

fn probe_params() -> DriverProbeParams {
    DriverProbeParams {
        agent_id: AgentId::from("codex"),
        agent_settings: Map::new(),
        cwd: None,
    }
}

#[tokio::test]
async fn probe_reports_version_account_and_models() {
    let (d, world) = driver();
    let p = d.probe(&probe_params()).await;
    assert!(p.installed);
    assert_eq!(p.version.as_deref(), Some("0.173.0"));
    assert_eq!(p.authenticated, Some(true));
    assert_eq!(p.billing, Some(Billing::Subscription));
    assert_eq!(p.message, None);
    let models: Vec<(&str, bool, usize)> = p
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.default, m.efforts.len()))
        .collect();
    assert_eq!(
        models,
        [("gpt-5.5-codex", true, 3), ("gpt-5.5-mini", false, 3)]
    );
    assert!(p.config.iter().any(|o| o.key == "effort"));
    assert!(p.capabilities.is_some());
    assert_eq!(world.launches.load(Ordering::SeqCst), 1);
    assert_eq!(world.kills.load(Ordering::SeqCst), 1);
    // Only session-independent methods: no thread or turn was started.
    assert!(world.calls("thread/start").is_empty());

    *world.account.lock().unwrap() =
        json!({"account": {"type": "apiKey"}, "requiresOpenaiAuth": true});
    assert_eq!(
        d.probe(&probe_params()).await.billing,
        Some(Billing::Metered)
    );

    *world.account.lock().unwrap() = json!({"account": null, "requiresOpenaiAuth": true});
    let p = d.probe(&probe_params()).await;
    assert_eq!(p.authenticated, Some(false));
    assert!(p.message.unwrap().contains("codex login"));

    *world.not_installed.lock().unwrap() = true;
    let p = d.probe(&probe_params()).await;
    assert!(!p.installed);
    assert!(p.message.is_some());
}

/// The model and effort a probe says a new session starts on.
fn start_defaults(p: &ac_protocol::driver::ProbeReport) -> (Vec<&str>, Option<&str>, Option<&str>) {
    let default_of = |key: &str| {
        p.config
            .iter()
            .find(|o| o.key == key)
            .and_then(|o| o.default.as_ref())
            .and_then(|v| v.as_str())
    };
    (
        p.models
            .iter()
            .filter(|m| m.default)
            .map(|m| m.id.as_str())
            .collect(),
        default_of("model"),
        default_of("effort"),
    )
}

#[tokio::test]
async fn probe_reports_the_model_and_effort_codex_is_configured_with() {
    let (d, world) = driver();
    // A Codex that does not know `config/read`: the catalog's default.
    let p = d.probe(&probe_params()).await;
    assert_eq!(
        start_defaults(&p),
        (vec!["gpt-5.5-codex"], Some("gpt-5.5-codex"), Some("medium"))
    );

    // `config.toml` names another model and effort: a thread started with
    // no model runs on those, so they are the defaults, not the catalog's.
    *world.config.lock().unwrap() = Some(json!({
        "model": "gpt-5.5-mini", "model_reasoning_effort": "high",
        "approval_policy": "on-request", "some_future_member": {"x": [1, 2]}
    }));
    let mut params = probe_params();
    params.cwd = Some("/w/project".into());
    let p = d.probe(&params).await;
    assert_eq!(
        start_defaults(&p),
        (vec!["gpt-5.5-mini"], Some("gpt-5.5-mini"), Some("high"))
    );
    let caps = p.capabilities.as_ref().unwrap();
    assert_eq!(caps.config, p.config);
    // Asked for the directory the probe runs in, without the layers.
    let read = world.calls("config/read").pop().unwrap();
    assert_eq!(read, json!({"cwd": "/w/project", "includeLayers": false}));

    // Only an effort is configured: the catalog's model, that effort.
    *world.config.lock().unwrap() = Some(json!({"model": null, "model_reasoning_effort": "low"}));
    let p = d.probe(&probe_params()).await;
    assert_eq!(
        start_defaults(&p),
        (vec!["gpt-5.5-codex"], Some("gpt-5.5-codex"), Some("low"))
    );
    assert_eq!(
        world.calls("config/read").pop().unwrap(),
        json!({"includeLayers": false})
    );

    // A model the catalog does not list (a custom one): no listed model is
    // the default, and the option still names what a session starts on.
    *world.config.lock().unwrap() = Some(json!({"model": "my-own-model"}));
    let p = d.probe(&probe_params()).await;
    assert_eq!(
        start_defaults(&p),
        (vec![], Some("my-own-model"), Some("medium"))
    );

    // An answer of another shape is no answer.
    *world.config.lock().unwrap() =
        Some(json!({"model": {"name": "x"}, "model_reasoning_effort": 3}));
    let p = d.probe(&probe_params()).await;
    assert_eq!(
        start_defaults(&p),
        (vec!["gpt-5.5-codex"], Some("gpt-5.5-codex"), Some("medium"))
    );
    assert!(world.calls("thread/start").is_empty());
}

#[tokio::test]
async fn images_are_sent_as_data_urls() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let mut input = text("look");
    input.push(ac_protocol::model::ContentBlock::Image(
        ac_protocol::model::ImageBlock {
            media_type: "image/png".into(),
            data: Some("AAAA".into()),
            size: None,
        },
    ));
    s.turn(input).await;
    let turn = world.calls("turn/start").pop().unwrap();
    assert_eq!(
        turn["input"],
        json!([{"type": "text", "text": "look"},
               {"type": "image", "url": "data:image/png;base64,AAAA"}])
    );
    assert_eq!(s.finish().await, vec![]);
}

#[test]
fn descriptor_names_the_kind() {
    let d = ac_driver_codex::CodexDriver::new();
    assert_eq!(d.descriptor().kind.as_str(), ac_driver_codex::CODEX_KIND);
}
