//! The first security review's scenarios run through a native session:
//! protected git and config paths, search under read denies, subagents
//! keeping their caller's restrictions, private fetch targets, and agent
//! files usable as subagents.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_agent::{AgentDefinition, AgentMode};
use ac_driver_api::Driver;
use ac_llm::ModelRequest;
use ac_protocol::driver::{DriverEvent, DriverProbeParams};
use ac_protocol::model::{OptionResolution, PermissionMode, RequestBody, Resolution};
use common::*;
use serde_json::{Value, json};

/// `tool:<name>:<json input>` calls that tool; after results, "done".
fn router(req: &ModelRequest) -> Reply {
    if ends_with_results(req) {
        return text("done");
    }
    let t = last_user_text(req);
    let t = t.lines().last().unwrap_or_default().to_owned();
    match t.strip_prefix("tool:").and_then(|r| r.split_once(':')) {
        Some((name, input)) => call("c1", name, serde_json::from_str::<Value>(input).unwrap()),
        None => text("hi"),
    }
}

fn requests_in(events: &[DriverEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .count()
}

fn deny() -> Resolution {
    Resolution::Option(OptionResolution {
        option_id: "deny".into(),
        note: None,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn accept_edits_asks_before_writing_git_or_agent_config() {
    let bed = Bed::new(FakeProvider::new(router));
    bed.write(".git/config", "[core]\n");
    let mut s = bed.open(json!({"permission_mode": "accept_edits"})).await;
    for path in [
        ".git/config",
        ".git/hooks/pre-commit",
        ".agentcode/agents/evil.md",
        "AGENTS.md",
    ] {
        let input = json!({"path": path, "content": "x"});
        s.start(&format!("tool:write:{input}")).await;
        let req = s.wait_request().await;
        assert!(matches!(req.body, RequestBody::Permission(_)), "{path}");
        s.resolve(&req.id, deny()).await;
        s.turn_end().await;
    }
    assert_eq!(bed.read(".git/config").as_deref(), Some("[core]\n"));
    assert!(bed.read("AGENTS.md").is_none());
    // An ordinary file still needs no answer.
    let events = s
        .turn(&format!(
            "tool:write:{}",
            json!({"path": "src/a.rs", "content": "x"})
        ))
        .await;
    assert_eq!(requests_in(&events), 0);
    assert!(bed.read("src/a.rs").is_some());
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reading_git_config_asks() {
    let bed = Bed::new(FakeProvider::new(router));
    bed.write(".git/config", "url = https://u:token@example.com/r\n");
    bed.write("README.md", "hello\n");
    let mut s = bed.open(json!({})).await;
    s.start(&format!("tool:read:{}", json!({"path": ".git/config"})))
        .await;
    let req = s.wait_request().await;
    s.resolve(&req.id, deny()).await;
    s.turn_end().await;
    let events = s
        .turn(&format!("tool:read:{}", json!({"path": "README.md"})))
        .await;
    assert_eq!(requests_in(&events), 0);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn search_skips_files_a_read_rule_denies() {
    let provider = FakeProvider::new(router);
    let bed = Bed::new(provider.clone());
    bed.write("secrets/prod.key", "PROD_SECRET=hunter2\n");
    bed.write("src/main.rs", "fn main() {} // SECRET handling\n");
    let settings = json!({
        "project_permissions": [{"action": "read", "resource": "secrets/**", "effect": "deny"}]
    });
    let mut s = bed.open(settings).await;
    for (tool, input) in [
        ("grep", json!({"pattern": "SECRET"})),
        ("grep", json!({"pattern": ".", "files_only": true})),
        ("glob", json!({"pattern": "**/*"})),
    ] {
        let events = s.turn(&format!("tool:{tool}:{input}")).await;
        assert_eq!(requests_in(&events), 0);
        let r = results(provider.requests().last().unwrap());
        assert!(!r[0].1.contains("hunter2"), "{tool}: {}", r[0].1);
        assert!(!r[0].1.contains("prod.key"), "{tool}: {}", r[0].1);
        assert!(r[0].1.contains("main.rs"), "{tool}: {}", r[0].1);
    }
    s.finish().await;
}

fn helper() -> AgentDefinition {
    AgentDefinition {
        id: "helper".into(),
        description: Some("Writes things.".into()),
        model: None,
        effort: None,
        mode: AgentMode::Subagent,
        permission_mode: None,
        permissions: vec![],
        mcp: None,
        prompt: "You help.".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_keeps_its_callers_denies() {
    let provider = FakeProvider::new(|req| {
        let child = req
            .system
            .as_deref()
            .unwrap_or_default()
            .starts_with("You help.");
        match (child, ends_with_results(req)) {
            (true, false) => call("k1", "write", json!({"path": "src/a.txt", "content": "x"})),
            (true, true) => text("tried"),
            (false, false) => call(
                "t1",
                "task",
                json!({"agent": "helper", "prompt": "write a.txt"}),
            ),
            (false, true) => text("done"),
        }
    });
    let bed = Bed::with_agents(provider.clone(), vec![helper()]);
    let settings = json!({
        "permission_mode": "accept_edits",
        "permissions": [{"action": "edit", "resource": "src/**", "effect": "deny"}]
    });
    let mut s = bed.open(settings).await;
    let events = s.turn("go").await;
    assert_eq!(requests_in(&events), 0);
    assert!(
        bed.read("src/a.txt").is_none(),
        "the child wrote despite the deny"
    );
    let child_results: Vec<_> = provider
        .requests()
        .iter()
        .filter(|r| {
            r.system
                .as_deref()
                .unwrap_or_default()
                .starts_with("You help.")
        })
        .flat_map(results)
        .collect();
    assert!(
        child_results
            .iter()
            .any(|r| r.2 && r.1.contains("Permission denied")),
        "{child_results:?}"
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn private_fetch_targets_are_refused_without_a_rule_naming_them() {
    let provider = FakeProvider::new(router);
    let bed = Bed::new(provider.clone());
    let settings = json!({
        "permission_mode": "full_access",
        "permissions": [{"action": "fetch", "resource": "https://*/*", "effect": "allow"}]
    });
    let mut s = bed.open(settings).await;
    for url in [
        "http://127.0.0.1:9/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]:9/",
        "http://localhost:9/",
    ] {
        let events = s
            .turn(&format!("tool:web_fetch:{}", json!({"url": url})))
            .await;
        assert_eq!(requests_in(&events), 0);
        let r = results(provider.requests().last().unwrap());
        assert!(r[0].2 && r[0].1.contains("private"), "{url}: {r:?}");
    }
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_file_marked_as_a_subagent_opens_and_probes() {
    let mut def = helper();
    def.id = "reviewer".into();
    def.mode = AgentMode::All;
    def.model = Some(MODEL.into());
    def.permission_mode = Some(PermissionMode::Plan);
    let bed = Bed::with_agents(FakeProvider::new(router), vec![def]);
    // The server passes the file's other keys as settings, `mode` among
    // them; the model goes to the default config, not the settings.
    let Value::Object(settings) = json!({"mode": "all"}) else {
        unreachable!()
    };
    let report = bed
        .driver
        .probe(&DriverProbeParams {
            agent_id: "reviewer".into(),
            agent_settings: settings.clone(),
            cwd: None,
        })
        .await;
    assert!(
        report.message.is_none(),
        "unexpected probe message: {:?}",
        report.message
    );
    assert_eq!(report.authenticated, Some(true));
    let mut params = bed.params(Value::Object(settings));
    params.agent_id = "reviewer".into();
    params.config.model = None;
    let mut s = bed.open_with(params).await;
    s.turn("hello").await;
    s.finish().await;
}

/// A subagent started by a plan-mode subagent stays in plan mode, though
/// the session runs in accept_edits and its own definition names no mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_subagent_keeps_its_callers_mode() {
    let provider = FakeProvider::new(|req| {
        let system = req.system.as_deref().unwrap_or_default();
        let done = ends_with_results(req);
        if system.starts_with("You help.") {
            return if done {
                text("tried")
            } else {
                call("k1", "write", json!({"path": "src/a.txt", "content": "x"}))
            };
        }
        if system.starts_with("You plan.") {
            return if done {
                text("planned")
            } else {
                call(
                    "p1",
                    "task",
                    json!({"agent": "helper", "prompt": "write a.txt"}),
                )
            };
        }
        if done {
            text("done")
        } else {
            call("t1", "task", json!({"agent": "planner", "prompt": "plan"}))
        }
    });
    let planner = AgentDefinition {
        id: "planner".into(),
        description: Some("Plans.".into()),
        permission_mode: Some(PermissionMode::Plan),
        prompt: "You plan.".into(),
        ..helper()
    };
    let bed = Bed::with_agents(provider.clone(), vec![helper(), planner]);
    let settings = json!({
        "permission_mode": "accept_edits",
        "limits": {"subagent_depth": 2}
    });
    let mut s = bed.open(settings).await;
    let events = s.turn("go").await;
    assert_eq!(requests_in(&events), 0);
    assert!(
        bed.read("src/a.txt").is_none(),
        "the grandchild wrote in plan mode"
    );
    s.finish().await;
}

fn link(bed: &Bed, target: &str) {
    let work = bed.work.path();
    std::os::unix::fs::symlink(work.join(target), work.join(".agentcode")).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn every_session_asks_before_writing_where_its_agentcode_resolves() {
    // A driver built with no project directories to protect, as for an
    // untrusted project.
    let bed = Bed::new(FakeProvider::new(router));
    bed.write("conf/agents/helper.md", "---\ndriver: native\n---\n");
    link(&bed, "conf");
    let mut s = bed.open(json!({"permission_mode": "accept_edits"})).await;
    for path in [
        "conf/agents/evil.md",
        "conf/config.toml",
        ".agentcode/agents/evil.md",
    ] {
        let input = json!({"path": path, "content": "x"});
        s.start(&format!("tool:write:{input}")).await;
        let req = s.wait_request().await;
        assert!(matches!(req.body, RequestBody::Permission(_)), "{path}");
        s.resolve(&req.id, deny()).await;
        s.turn_end().await;
    }
    assert!(bed.read("conf/agents/evil.md").is_none());
    assert!(bed.read("conf/config.toml").is_none());

    // A link made during the session is followed too.
    std::fs::remove_file(bed.work.path().join(".agentcode")).unwrap();
    bed.write("other/keep.txt", "x");
    link(&bed, "other");
    let input = json!({"path": "other/agents/evil.md", "content": "x"});
    s.start(&format!("tool:write:{input}")).await;
    let req = s.wait_request().await;
    s.resolve(&req.id, deny()).await;
    s.turn_end().await;
    // conf/ is an ordinary directory again.
    let input = json!({"path": "conf/notes.md", "content": "x"});
    let events = s.turn(&format!("tool:write:{input}")).await;
    assert_eq!(requests_in(&events), 0);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dangling_agentcode_link_still_guards_its_target() {
    // `.agentcode` points at a directory that does not exist yet: writing
    // there would create the configuration the server then reads.
    let bed = Bed::new(FakeProvider::new(router));
    bed.write("README.md", "x");
    link(&bed, "conf");
    let mut s = bed.open(json!({"permission_mode": "accept_edits"})).await;
    let input = json!({"path": "conf/agents/evil.md", "content": "x"});
    s.start(&format!("tool:write:{input}")).await;
    let req = s.wait_request().await;
    assert!(matches!(req.body, RequestBody::Permission(_)));
    s.resolve(&req.id, deny()).await;
    s.turn_end().await;
    assert!(bed.read("conf/agents/evil.md").is_none());
    s.finish().await;
}
