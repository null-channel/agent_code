//! Permission modes and rules: asking, allowing once, for the session and
//! always (persisted per project), denying with a note, and the precedence
//! of project rules over agent rules.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_llm::ModelRequest;
use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{
    ConfigValue, DeclinedResolution, ItemStatus, OptionResolution, PermissionOptionKind,
    RequestBody, Resolution,
};
use common::*;
use serde_json::json;

/// `bash:<command>` runs a command, `write:<path>` writes a file; anything
/// else is answered with text. After tool results: "done".
fn router(req: &ModelRequest) -> Reply {
    if ends_with_results(req) {
        return text("done");
    }
    let t = last_user_text(req);
    let t = t.lines().last().unwrap_or_default();
    if let Some(cmd) = t.strip_prefix("bash:") {
        call("c1", "bash", json!({"command": cmd}))
    } else if let Some(path) = t.strip_prefix("write:") {
        call("c1", "write", json!({"path": path, "content": "x\n"}))
    } else {
        text("hi")
    }
}

fn option(id: &str, note: Option<&str>) -> Resolution {
    Resolution::Option(OptionResolution {
        option_id: id.into(),
        note: note.map(str::to_owned),
    })
}

fn requests_in(events: &[DriverEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .count()
}

fn tool_names(req: &ModelRequest) -> Vec<String> {
    req.tools.iter().map(|t| t.name.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn ask_mode_asks_before_edits_and_commands() {
    let bed = Bed::new(FakeProvider::new(router));
    let mut s = bed.open(json!({})).await;
    s.start("write:a.txt").await;
    let req = s.wait_request().await;
    let RequestBody::Permission(p) = &req.body else {
        panic!("not a permission request");
    };
    let kinds: Vec<_> = p
        .permission
        .options
        .iter()
        .map(|o| o.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        [
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowSession,
            PermissionOptionKind::AllowAlways,
            PermissionOptionKind::Deny
        ]
    );
    assert!(req.item_id.is_some(), "linked to the tool call item");
    s.resolve(&req.id, option("allow_once", None)).await;
    s.turn_end().await;
    assert_eq!(bed.read("a.txt").as_deref(), Some("x\n"));
    // Allowed once: the same edit asks again.
    s.start("write:a.txt").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("allow_once", None)).await;
    s.turn_end().await;
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn accept_edits_allows_edits_but_asks_for_commands() {
    let bed = Bed::new(FakeProvider::new(router));
    let mut s = bed.open(json!({"permission_mode": "accept_edits"})).await;
    let events = s.turn("write:b.txt").await;
    assert_eq!(requests_in(&events), 0);
    assert!(bed.read("b.txt").is_some());
    s.start("bash:true").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", None)).await;
    s.turn_end().await;
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_mode_offers_no_editing_tools() {
    let provider = FakeProvider::new(router);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "plan"})).await;
    let events = s.turn("write:c.txt").await;
    assert_eq!(requests_in(&events), 0);
    assert!(bed.read("c.txt").is_none());
    let names = tool_names(&provider.requests()[0]);
    for hidden in ["write", "edit", "bash"] {
        assert!(!names.contains(&hidden.to_owned()), "{names:?}");
    }
    for shown in ["read", "glob", "grep", "todo", "question"] {
        assert!(names.contains(&shown.to_owned()), "{names:?}");
    }
    let r = results(&provider.requests()[1]);
    assert!(r[0].2 && r[0].1.contains("no tool named"), "{r:?}");
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn full_access_never_asks() {
    let bed = Bed::new(FakeProvider::new(router));
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    let events = s.turn("bash:echo hello > out.txt").await;
    assert_eq!(requests_in(&events), 0);
    assert_eq!(bed.read("out.txt").as_deref(), Some("hello\n"));
    // Command output streamed into a terminal block.
    let tools = tool_items(&events);
    assert_eq!(tools[0].status, ItemStatus::Completed);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn permission_mode_changes_apply_at_once() {
    let bed = Bed::new(FakeProvider::new(router));
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    let effect = s
        .session()
        .set_config("permission_mode", ConfigValue::String("ask".into()))
        .await
        .unwrap();
    assert_eq!(effect, ac_protocol::model::ConfigEffect::Immediate);
    s.start("bash:true").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("allow_once", None)).await;
    s.turn_end().await;
    let err = s
        .session()
        .set_config("permission_mode", ConfigValue::String("auto".into()))
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::Unsupported
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deny_passes_the_note_to_the_model() {
    let provider = FakeProvider::new(router);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.start("write:d.txt").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", Some("not that file")))
        .await;
    let events = s.turn_end().await;
    assert!(bed.read("d.txt").is_none());
    assert_eq!(tool_items(&events)[0].status, ItemStatus::Failed);
    let r = results(&provider.requests()[1]);
    assert!(r[0].2 && r[0].1.contains("not that file"), "{r:?}");

    // Declining counts as a denial, with its note.
    s.start("write:d.txt").await;
    let req = s.wait_request().await;
    let res = Resolution::Declined(DeclinedResolution {
        note: Some("ask me later".into()),
    });
    s.resolve(&req.id, res).await;
    s.turn_end().await;
    let r = results(&provider.requests()[3]);
    assert!(r[0].2 && r[0].1.contains("ask me later"), "{r:?}");
    assert!(bed.read("d.txt").is_none());
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn allow_for_session_lasts_for_the_session_only() {
    let bed = Bed::new(FakeProvider::new(router));
    let mut s = bed.open(json!({})).await;
    s.start("bash:true").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("allow_session", None)).await;
    s.turn_end().await;
    let events = s.turn("bash:true").await;
    assert_eq!(requests_in(&events), 0);
    // A different command still asks.
    s.start("bash:echo hi").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", None)).await;
    s.turn_end().await;
    s.finish().await;

    let mut s = bed.open(json!({})).await;
    s.start("bash:true").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", None)).await;
    s.turn_end().await;
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn always_allow_is_saved_for_the_project() {
    let provider = FakeProvider::new(router);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.start("bash:true").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("allow_always", None)).await;
    s.turn_end().await;
    s.finish().await;

    // A new driver on the same state directory (a restart), new session.
    let driver = Bed::driver(&provider, bed.state.path(), Vec::new());
    let mut s = S::open(&driver, bed.params(json!({}))).await;
    let events = s.turn("bash:true").await;
    assert_eq!(requests_in(&events), 0, "always-allow was remembered");
    s.start("bash:false").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", None)).await;
    s.turn_end().await;
    s.finish().await;

    // Another project does not get it.
    let other = tempfile::tempdir().unwrap();
    let mut params = bed.params(json!({}));
    params.cwd = other.path().to_string_lossy().into_owned();
    let mut s = S::open(&driver, params).await;
    s.start("bash:true").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", None)).await;
    s.turn_end().await;
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn project_deny_cannot_be_overridden_by_agent_rules() {
    let provider = FakeProvider::new(router);
    let bed = Bed::new(provider.clone());
    let settings = json!({
        "permission_mode": "full_access",
        "project_permissions": [{"action": "edit", "resource": "secret/**", "effect": "deny"}],
        "permissions": [{"action": "edit", "resource": "**", "effect": "allow"}]
    });
    let mut s = bed.open(settings).await;
    let events = s.turn("write:secret/key.txt").await;
    assert_eq!(requests_in(&events), 0);
    assert!(bed.read("secret/key.txt").is_none());
    let r = results(&provider.requests()[1]);
    assert!(r[0].2 && r[0].1.contains("Permission denied"), "{r:?}");
    // Elsewhere the agent rule applies.
    s.turn("write:open/ok.txt").await;
    assert!(bed.read("open/ok.txt").is_some());
    s.finish().await;

    // A user-config deny of every command hides the tool, whatever the
    // agent rules say.
    let settings = json!({
        "user_permissions": [{"action": "execute", "resource": "*", "effect": "deny"}],
        "permissions": [{"action": "execute", "resource": "*", "effect": "allow"}]
    });
    let mut s = bed.open(settings).await;
    s.turn("hello").await;
    let names = tool_names(provider.requests().last().unwrap());
    assert!(!names.contains(&"bash".to_owned()), "{names:?}");
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_rules_apply_in_order() {
    let bed = Bed::new(FakeProvider::new(router));
    let settings = json!({
        "permissions": [
            {"action": "execute", "resource": "*", "effect": "deny"},
            {"action": "execute", "resource": "echo *", "effect": "allow"}
        ]
    });
    let mut s = bed.open(settings).await;
    let events = s.turn("bash:echo fine").await;
    assert_eq!(requests_in(&events), 0);
    assert_eq!(tool_items(&events)[0].status, ItemStatus::Completed);
    // `echo *` does not cover a redirection into a file: that asks.
    s.start("bash:echo fine > e.txt").await;
    let req = s.wait_request().await;
    s.resolve(&req.id, option("deny", None)).await;
    s.turn_end().await;
    assert!(bed.read("e.txt").is_none());
    let events = s.turn("bash:touch f.txt").await;
    assert_eq!(requests_in(&events), 0);
    assert!(bed.read("f.txt").is_none());
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_settings_are_rejected_clearly() {
    let bed = Bed::new(FakeProvider::new(router));
    for (settings, needle) in [
        (json!({"permision_mode": "ask"}), "permision_mode"),
        (
            json!({"permissions": [{"action": "edit", "resource": "a[", "effect": "allow"}]}),
            "glob",
        ),
        (json!({"mcp": ["github"]}), "github"),
        (json!({"subagents": ["nobody"]}), "nobody"),
    ] {
        let err = S::try_open(&bed.driver, bed.params(settings))
            .await
            .err()
            .unwrap();
        assert_eq!(
            err.code(),
            ac_protocol::driver::DriverErrorCode::InvalidParams
        );
        assert!(err.to_string().contains(needle), "{err}");
    }
    let mut params = bed.params(json!({}));
    params.config.model = Some("nowhere/model".into());
    let err = S::try_open(&bed.driver, params).await.err().unwrap();
    assert!(err.to_string().contains("nowhere"), "{err}");
}
