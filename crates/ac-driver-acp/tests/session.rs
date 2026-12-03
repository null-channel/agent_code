//! Capabilities, configuration, authentication, resuming, and how updates
//! map to items and usage.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_driver_api::{Driver, NullHost};
use ac_protocol::driver::{
    DriverErrorCode, DriverEvent, McpHttpServer, McpServer, McpStdioServer, ResumeToken,
};
use ac_protocol::model::{
    ConfigEffect, ConfigValue, CostDetail, ItemBody, PermissionMode, PlanEntryStatus, Reasoning,
    SystemPrompt, ToolContent, ToolKind, UsageDetail,
};
use common::{FakeConfig, FakeConnector, driver, messages, open, open_params, open_with};
use serde_json::json;
use tokio::sync::mpsc;

#[tokio::test]
async fn a_minimal_agent_declares_only_the_baseline() {
    let c = FakeConnector::new(FakeConfig::minimal());
    let s = open(&c).await;
    let DriverEvent::Ready(ready) = &s.events[0] else {
        unreachable!()
    };
    assert!(ready.resume_token.is_none());
    let caps = ready.capabilities.clone().unwrap();
    assert!(!caps.resume && !caps.images && !caps.steer && !caps.fork && !caps.plan);
    assert_eq!(caps.reasoning, Reasoning::None);
    assert_eq!(caps.usage, UsageDetail::ContextOnly);
    assert_eq!(caps.cost, CostDetail::Cumulative);
    assert_eq!(caps.system_prompt, SystemPrompt::None);
    assert!(caps.questions && caps.mcp_passthrough);
    assert!(caps.config.is_empty() && caps.permission_modes.is_empty());
    // What we advertised to the agent.
    let init = &c.received("initialize")[0]["params"];
    assert_eq!(init["protocolVersion"], 1);
    assert_eq!(init["clientCapabilities"]["fs"]["readTextFile"], true);
    assert_eq!(init["clientCapabilities"]["fs"]["writeTextFile"], true);
    assert_eq!(init["clientCapabilities"]["terminal"], true);
    assert!(init["clientCapabilities"]["elicitation"]["form"].is_object());
    assert!(s.finish().await.is_empty());
}

#[tokio::test]
async fn a_full_agent_declares_what_it_advertises() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let caps = s.s().capabilities();
    assert!(caps.resume && caps.images);
    assert_eq!(caps.system_prompt, SystemPrompt::Append);
    let keys: Vec<_> = caps.config.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, vec!["model", "mode", "verbose"]);
    assert_eq!(
        caps.permission_modes,
        vec![PermissionMode::Ask, PermissionMode::Plan]
    );
    // The commands sent right after session/new are in the opening caps.
    assert_eq!(caps.commands[0].name, "compact");
    let DriverEvent::Ready(ready) = &s.events[0] else {
        unreachable!()
    };
    assert_eq!(ready.config.model.as_deref(), Some("fast"));
    assert_eq!(ready.config.permission_mode, Some(PermissionMode::Ask));
    assert_eq!(
        ready.resume_token,
        Some(ResumeToken(r#"{"session_id":"s1"}"#.into()))
    );
    assert!(s.finish().await.is_empty());
}

#[tokio::test]
async fn set_config_uses_config_options_and_reports_side_effects() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let effect = s.s().set_config("model", "smart".into()).await.unwrap();
    assert_eq!(effect, ConfigEffect::Immediate);
    let sent = &c.received("session/set_config_option")[0]["params"];
    assert_eq!(sent["configId"], "model");
    assert_eq!(sent["value"], "smart");
    s.s().set_config("verbose", true.into()).await.unwrap();
    let sent = &c.received("session/set_config_option")[1]["params"];
    assert_eq!(
        (sent["type"].clone(), sent["value"].clone()),
        (json!("boolean"), json!(true))
    );
    // Setting the permission mode moves `mode` too: announced.
    s.s()
        .set_config("permission_mode", "plan".into())
        .await
        .unwrap();
    let e = s.next().await;
    let DriverEvent::ConfigChanged(cc) = e else {
        panic!("{e:?}")
    };
    assert_eq!(cc.config.permission_mode, Some(PermissionMode::Plan));
    assert_eq!(
        cc.config.options.get("mode"),
        Some(&ConfigValue::String("plan".into()))
    );
    assert_eq!(cc.config.model.as_deref(), Some("smart"));
    let err = s
        .s()
        .set_config("permission_mode", "full_access".into())
        .await
        .unwrap_err();
    assert_eq!(err.code(), DriverErrorCode::Unsupported);
    let err = s.s().set_config("model", "huge".into()).await.unwrap_err();
    assert_eq!(err.code(), DriverErrorCode::InvalidParams);
    assert!(s.finish().await.is_empty());
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}

#[tokio::test]
async fn initial_config_mcp_servers_and_system_prompt_are_passed() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut params = open_params("/w");
    params.config.model = Some("smart".into());
    params.system_prompt = Some("Be brief.".into());
    params.mcp_servers = vec![
        McpServer::Stdio(McpStdioServer {
            name: "files".into(),
            command: vec!["mcp-files".into(), "--root".into(), "/w".into()],
            env: [("K".to_owned(), "V".to_owned())].into_iter().collect(),
            cwd: None,
        }),
        McpServer::Http(McpHttpServer {
            name: "web".into(),
            url: "http://localhost:1/mcp".into(),
            headers: Default::default(),
        }),
    ];
    let s = open_with(&c, params, Arc::new(NullHost)).await;
    let DriverEvent::Ready(ready) = &s.events[0] else {
        unreachable!()
    };
    assert_eq!(ready.config.model.as_deref(), Some("smart"));
    let new = &c.received("session/new")[0]["params"];
    assert_eq!(new["cwd"], "/w");
    assert_eq!(new["mcpServers"][0]["command"], "mcp-files");
    assert_eq!(new["mcpServers"][0]["args"], json!(["--root", "/w"]));
    assert_eq!(
        new["mcpServers"][0]["env"],
        json!([{"name": "K", "value": "V"}])
    );
    assert_eq!(new["mcpServers"][1]["type"], "http");
    assert_eq!(new["systemPrompt"]["mode"], "append");
    assert_eq!(new["systemPrompt"]["content"][0]["text"], "Be brief.");
    assert!(s.finish().await.is_empty());
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}

#[tokio::test]
async fn authentication_uses_an_agent_method_or_explains_how_to_sign_in() {
    let mut config = FakeConfig::minimal();
    config.auth_required = true;
    config.init["authMethods"] = json!([
        {"id": "login", "name": "Log in", "type": "terminal", "args": ["--login"]},
        {"id": "oauth", "name": "OAuth"}
    ]);
    let c = FakeConnector::new(config.clone());
    let s = open(&c).await;
    assert_eq!(c.received("authenticate")[0]["params"]["methodId"], "oauth");
    assert!(s.finish().await.is_empty());

    config.init["authMethods"] =
        json!([{"id": "login", "name": "Log in", "type": "terminal", "args": ["--login"]}]);
    let c = FakeConnector::new(config);
    let (tx, mut rx) = mpsc::channel(16);
    let Err(err) = driver(&c)
        .open(open_params("/tmp"), Arc::new(NullHost), tx)
        .await
    else {
        panic!("open succeeded");
    };
    assert_eq!(err.code(), DriverErrorCode::NotAuthenticated);
    assert!(err.message().contains("fake-agent --login"), "{err}");
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn resume_uses_session_resume_and_load_drops_the_replay() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut params = open_params("/tmp");
    params.resume = Some(ResumeToken(r#"{"session_id":"s1"}"#.into()));
    let s = open_with(&c, params.clone(), Arc::new(NullHost)).await;
    assert_eq!(c.received("session/resume")[0]["params"]["sessionId"], "s1");
    assert!(s.finish().await.is_empty());

    let mut config = FakeConfig::full();
    config.init["agentCapabilities"]["sessionCapabilities"] = json!({});
    let c = FakeConnector::new(config);
    let mut s = open_with(&c, params.clone(), Arc::new(NullHost)).await;
    assert_eq!(c.received("session/load")[0]["params"]["sessionId"], "s1");
    let events = s.turn("hello").await;
    // Only this turn's message: the replayed history was dropped.
    assert_eq!(messages(&events), vec!["Hello world"]);
    assert!(s.finish().await.is_empty());

    let c = FakeConnector::new(FakeConfig::minimal());
    let (tx, _rx) = mpsc::channel(16);
    let Err(err) = driver(&c).open(params, Arc::new(NullHost), tx).await else {
        panic!("open succeeded");
    };
    assert_eq!(err.code(), DriverErrorCode::Unsupported);
}

#[tokio::test]
async fn thoughts_plans_diffs_usage_and_modes_map_to_events() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let events = s.turn("rich").await;
    // Reasoning is declared before the first reasoning item.
    let declared = events
        .iter()
        .position(|e| matches!(e, DriverEvent::ConfigChanged(c) if c.capabilities.as_ref().is_some_and(|c| c.reasoning == Reasoning::Full)))
        .expect("reasoning declared");
    let reasoning = events
        .iter()
        .position(|e| matches!(e, DriverEvent::ItemStarted(i) if matches!(i.item.body, ItemBody::Reasoning(_))))
        .expect("reasoning item");
    assert!(declared < reasoning);
    let caps = s.s().capabilities();
    assert!(caps.plan);
    assert_eq!(caps.usage, UsageDetail::PerTurn);
    // One plan item, updated, completed with the final entries.
    let plan = events
        .iter()
        .find_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ItemBody::Plan(p) => Some(p.clone()),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    assert!(
        plan.entries
            .iter()
            .all(|e| e.status == PlanEntryStatus::Completed)
    );
    // The edit carries a unified diff and its location.
    let edit = events
        .iter()
        .find_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ItemBody::ToolCall(t) if t.tool.kind == ToolKind::Edit => Some(t.clone()),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    let ToolContent::Diff(d) = &edit.content[0] else {
        panic!("{:?}", edit.content)
    };
    assert_eq!((d.added, d.removed), (1, 1));
    assert_eq!(edit.locations[0].line, Some(2));
    // Per-turn tokens from _meta, in the usage and the final turn usage.
    let DriverEvent::TurnCompleted(done) = events.last().unwrap() else {
        unreachable!()
    };
    let usage = done.usage.clone().unwrap();
    assert_eq!(usage.tokens.unwrap().input, Some(40));
    assert_eq!(usage.context.unwrap().used, 10);
    // The agent switched mode by itself.
    assert!(events.iter().any(|e| matches!(e, DriverEvent::ConfigChanged(c) if c.config.permission_mode == Some(PermissionMode::Plan))));
    assert_eq!(messages(&events), vec!["Done"]);
    assert!(s.finish().await.is_empty());
}

#[tokio::test]
async fn cost_is_reported_per_turn() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let first = s.turn("usage").await;
    let second = s.turn("usage").await;
    let cost = |events: &[DriverEvent]| match events.last() {
        Some(DriverEvent::TurnCompleted(t)) => t.usage.clone().unwrap().cost.unwrap().amount,
        _ => panic!(),
    };
    // The fake reports the same cumulative cost both times: 0.5, then 0.
    assert_eq!(cost(&first), 0.5);
    assert_eq!(cost(&second), 0.0);
    let usages: Vec<f64> = first
        .iter()
        .filter_map(|e| match e {
            DriverEvent::Usage(u) => u.usage.cost.as_ref().map(|c| c.amount),
            _ => None,
        })
        .collect();
    assert_eq!(usages, vec![0.25, 0.5]);
    assert!(s.finish().await.is_empty());
}

#[tokio::test]
async fn probe_reports_the_agent() {
    let c = FakeConnector::new(FakeConfig::full());
    let report = driver(&c)
        .probe(&ac_protocol::driver::DriverProbeParams {
            agent_id: ac_protocol::AgentId::from("fake"),
            agent_settings: open_params("/tmp").agent_settings,
            cwd: None,
        })
        .await;
    assert!(report.installed);
    assert_eq!(report.version.as_deref(), Some("1.2.3"));
    assert!(report.capabilities.unwrap().resume);
    assert_eq!(driver(&c).descriptor().kind.as_str(), ac_driver_acp::KIND);
}
