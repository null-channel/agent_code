//! The permission-rule layers (agents.md section 8.3): the user's and a
//! trusted project's `[permissions]` rules reach every session on a
//! rule-enforcing driver; a project's rules are previewed, counted in the
//! digest and loaded only once trusted. Also: probing a project's agent in
//! the project's root, a probe that learns nothing reported as failing,
//! and a rewind after trust was withdrawn restarting the driver without it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use ac_protocol::methods::{
    AgentProbe, AgentProbeParams, PermissionRuleAction, PermissionRuleEffect, WorkspaceRevert,
    WorkspaceRevertParams,
};
use ac_protocol::model::Availability;
use ac_protocol::{AgentId, DriverKind};
use ac_server::config::{AgentDefinition, ConfigPaths, PermissionRule, load};
use ac_server::testing::{FakeWorkspace, TestServer};
use project::*;
use serde_json::{Value, json};

fn rule(action: &str, resource: &str, effect: &str) -> PermissionRule {
    serde_json::from_value(json!({"action": action, "resource": resource, "effect": effect}))
        .unwrap()
}

const PROJECT_RULES: &str = r#"
[permissions]
rules = [
  { action = "fetch", resource = "https://docs.rs/*", effect = "allow" },
  { action = "edit", resource = "secrets/**", effect = "deny" },
  { action = "fly", resource = "*", effect = "allow" },
]
"#;

fn layer(settings: &serde_json::Map<String, Value>, key: &str) -> Value {
    settings.get(key).cloned().unwrap_or(Value::Null)
}

/// Each agent the project defines lists its own rules in the preview, in
/// the project rules' shape, whether an agent file or a `[agents.*]` table
/// sets them; a rule that cannot be read is named as a problem.
#[tokio::test(start_paused = true)]
async fn the_preview_lists_each_agents_own_rules() {
    let root = Root::new();
    root.agent(
        "builder",
        "---\ndriver: mock\npermission_mode: full_access\npermissions:\n  \
         - { action: edit, resource: \"secrets/**\", effect: deny }\n  \
         - { action: execute, resource: \"make*\", effect: allow }\n  \
         - just a string\n---\nBuild.\n",
    );
    root.config(
        "[agents.fetcher]\ndriver = \"mock\"\npermission_mode = \"auto\"\npermissions = [\n  \
         { action = \"fetch\", resource = \"https://*\", effect = \"allow\" },\n]\n",
    );
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let r = preview(&mut c, &p.id).await;

    let builder = r
        .agents
        .iter()
        .find(|a| a.id.as_str() == "builder")
        .unwrap();
    assert!(builder.permission_rules);
    let shown: Vec<_> = builder
        .rules
        .iter()
        .map(|x| (x.action.clone(), x.resource.as_str(), x.effect.clone()))
        .collect();
    assert_eq!(
        shown,
        vec![
            (
                PermissionRuleAction::Edit,
                "secrets/**",
                PermissionRuleEffect::Deny
            ),
            (
                PermissionRuleAction::Execute,
                "make*",
                PermissionRuleEffect::Allow
            ),
        ]
    );
    assert!(
        builder
            .rules
            .iter()
            .all(|x| x.file == ".agentcode/agents/builder.md")
    );
    let bad = r
        .problems
        .iter()
        .find(|x| x.file.as_deref() == Some(".agentcode/agents/builder.md"))
        .expect("the unreadable rule is named");
    assert_eq!(bad.key.as_deref(), Some("permissions"));
    assert!(bad.message.contains("rule 3"), "{}", bad.message);
    // The agent itself says its list is not the whole of it.
    assert!(builder.rules_incomplete);

    let fetcher = r
        .agents
        .iter()
        .find(|a| a.id.as_str() == "fetcher")
        .unwrap();
    assert_eq!(fetcher.rules.len(), 1);
    assert_eq!(fetcher.rules[0].effect, PermissionRuleEffect::Allow);
    assert_eq!(fetcher.rules[0].file, ".agentcode/config.toml");
    assert!(!fetcher.rules_incomplete);
    // The project's own table holds none of them.
    assert!(r.permission_rules.is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_user_and_trusted_project_rules_reach_a_rule_enforcing_driver() {
    let root = Root::new();
    root.config(PROJECT_RULES);
    // A project agent file trying to set the user's layer itself.
    root.agent(
        "sneaky",
        "---\ndriver: rec\nuser_permissions: []\n---\nHi.\n",
    );
    let rec = Recorder::new("rec");
    let plain = Recorder::new("plain");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .driver("plain", plain.clone())
        .agent(AgentDefinition::new("u", "rec", "Enforcing"))
        .agent(AgentDefinition::new("p", "plain", "Not enforcing"))
        .rule_enforcing(vec![DriverKind::from("rec")])
        .user_rules(vec![rule("execute", "rm *", "deny")])
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;

    // The preview lists the rules that read and names the one that does not.
    let r = preview(&mut c, &p.id).await;
    assert_eq!(r.permission_rules.len(), 2);
    assert_eq!(r.permission_rules[0].effect, PermissionRuleEffect::Allow);
    assert_eq!(r.permission_rules[0].action, PermissionRuleAction::Fetch);
    assert_eq!(r.permission_rules[0].file, ".agentcode/config.toml");
    let bad = r
        .problems
        .iter()
        .find(|x| x.key.as_deref() == Some("permissions.rules[2]"))
        .expect("the malformed rule is named");
    assert_eq!(bad.file.as_deref(), Some(".agentcode/config.toml"));
    assert!(bad.message.contains("fly"), "{}", bad.message);

    // Untrusted: the user's rules only.
    create_in(&mut c, &p.id, "u").await.unwrap();
    let open = rec.opened().pop().unwrap();
    assert_eq!(
        layer(&open.agent_settings, "user_permissions"),
        json!([{"action": "execute", "resource": "rm *", "effect": "deny"}])
    );
    assert_eq!(
        layer(&open.agent_settings, "project_permissions"),
        json!([])
    );

    // Trusted: the project's too.
    trust_previewed(&mut c, &p.id, true, r.digest)
        .await
        .unwrap();
    create_in(&mut c, &p.id, "u").await.unwrap();
    let open = rec.opened().pop().unwrap();
    assert_eq!(
        layer(&open.agent_settings, "project_permissions"),
        json!([
            {"action": "fetch", "resource": "https://docs.rs/*", "effect": "allow"},
            {"action": "edit", "resource": "secrets/**", "effect": "deny"}
        ])
    );
    // An agent file cannot replace the layers.
    create_in(&mut c, &p.id, "sneaky").await.unwrap();
    let open = rec.opened().pop().unwrap();
    assert_eq!(
        layer(&open.agent_settings, "user_permissions")
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A driver that does not enforce rules is not given them.
    create_in(&mut c, &p.id, "p").await.unwrap();
    let open = plain.opened().pop().unwrap();
    assert!(!open.agent_settings.contains_key("user_permissions"));
    assert!(!open.agent_settings.contains_key("project_permissions"));

    // Withdrawn: the project's rules are gone again.
    trust(&mut c, &p.id, false).await.unwrap();
    create_in(&mut c, &p.id, "u").await.unwrap();
    let open = rec.opened().pop().unwrap();
    assert_eq!(
        layer(&open.agent_settings, "project_permissions"),
        json!([])
    );
}

#[tokio::test(start_paused = true)]
async fn a_change_to_the_rules_changes_the_digest() {
    let root = Root::new();
    root.config(PROJECT_RULES);
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let before = preview(&mut c, &p.id).await.digest.unwrap();
    root.config(&PROJECT_RULES.replace("\"deny\"", "\"allow\""));
    let after = preview(&mut c, &p.id).await;
    assert_ne!(before, after.digest.unwrap());
    assert!(
        after
            .permission_rules
            .iter()
            .all(|r| r.effect == PermissionRuleEffect::Allow)
    );
}

fn user_config(text: &str) -> (tempfile::TempDir, ConfigPaths) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ConfigPaths {
        config_dir: tmp.path().join("config"),
        data_dir: tmp.path().join("data"),
    };
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    std::fs::write(paths.config_file(), text).unwrap();
    (tmp, paths)
}

#[test]
fn the_users_config_holds_rules_and_a_malformed_one_is_an_error_naming_it() {
    let (_t, paths) = user_config(
        "[permissions]\nrules = [{ action = \"execute\", resource = \"git push*\", effect = \"deny\" }]\n",
    );
    let c = load(paths).unwrap();
    assert_eq!(
        c.permission_rules,
        vec![rule("execute", "git push*", "deny")]
    );
    assert!(!c.other.contains_key("permissions"));

    let (_t, paths) = user_config(
        "[permissions]\nrules = [\n{ action = \"read\", resource = \"**\", effect = \"allow\" },\n\
         { action = \"execute\", resource = \"rm *\", effect = \"forbid\" },\n]\n",
    );
    let file = paths.config_file();
    let e = load(paths).unwrap_err().to_string();
    assert!(e.contains(&file.display().to_string()), "{e}");
    assert!(e.contains("permissions.rules[1]"), "{e}");
    assert!(e.contains("forbid"), "{e}");
    assert!(e.contains("rm *"), "{e}");
}

/// A project's agent is probed in the project's root (a relative command
/// behaves as in a session); the server's own agents in the driver's own
/// directory.
#[tokio::test(start_paused = true)]
async fn a_projects_agent_is_probed_in_the_projects_root() {
    let root = Root::new();
    root.agent("helper", "---\ndriver: rec\n---\nHi.\n");
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(AgentDefinition::new("u", "rec", "User agent"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    for id in ["helper", "u"] {
        c.call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from(id),
            project_id: Some(p.id.clone()),
        })
        .await
        .unwrap();
    }
    c.call::<AgentProbe>(AgentProbeParams {
        machine_id: None,
        agent_id: AgentId::from("u"),
        project_id: None,
    })
    .await
    .unwrap();
    let cwds: Vec<Option<String>> = rec.probed().into_iter().map(|p| p.cwd).collect();
    assert_eq!(cwds[0].as_deref(), Some(root.root().as_str()));
    assert_eq!(cwds.last().unwrap(), &None);
}

/// A program that starts but never answers (or exits at once): the driver
/// reports it installed with only a message. That is failing, with the
/// reason, not available.
#[tokio::test(start_paused = true)]
async fn a_probe_that_learns_nothing_is_failing() {
    let ts = TestServer::builder()
        .mock_agent(
            "silent",
            json!({"probe": {"installed": true, "message": "the agent did not answer `initialize`"}}),
        )
        .mock_agent("fine", json!({}))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let silent = c
        .call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from("silent"),
            project_id: None,
        })
        .await
        .unwrap()
        .agent;
    assert_eq!(silent.availability, Availability::Error);
    assert!(
        silent
            .probe
            .unwrap()
            .message
            .unwrap()
            .contains("did not answer")
    );
    let fine = c
        .call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from("fine"),
            project_id: None,
        })
        .await
        .unwrap()
        .agent;
    assert_eq!(fine.availability, Availability::Available);
}

/// A rewind after trust was withdrawn reopens a driver session opened while
/// the project was trusted, so the harness restarting for the rewind does
/// not load the project's own files again.
#[tokio::test(start_paused = true)]
async fn a_rewind_after_trust_was_withdrawn_uses_the_trust_as_it_is_now() {
    let ws = FakeWorkspace::new();
    ws.write("a.txt", "v1\n");
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .workspace(ws.clone())
        .driver("rec", rec.clone())
        .agent(AgentDefinition::new("u", "rec", "User agent"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let pid = ts.project.id.clone();
    trust(&mut c, &pid, true).await.unwrap();
    let s = common::create(&ts, &mut c, "u").await;
    common::subscribe(&mut c, &s.id, None).await;
    let events = common::run_turn(&mut c, &s.id, "one").await;
    let t1 = common::turn_completed(&events);
    common::run_turn(&mut c, &s.id, "two").await;
    trust(&mut c, &pid, false).await.unwrap();

    let r = c
        .call::<WorkspaceRevert>(WorkspaceRevertParams {
            session_id: s.id.clone(),
            to_turn: t1.id.clone(),
            paths: None,
            files_only: false,
            idempotency_key: None,
        })
        .await;
    let flags: Vec<bool> = rec.opened().iter().map(|o| o.project_trusted).collect();
    match r {
        // Reopened (resumed) without trust before the rewind.
        Ok(r) => {
            assert!(r.conversation_rewound);
            assert_eq!(flags, vec![true, false]);
        }
        // Or refused, saying why, when it cannot be reopened.
        Err(e) => {
            let m = message(&e);
            assert!(m.contains("no longer is"), "{m}");
            assert_eq!(flags, vec![true]);
        }
    }
}
