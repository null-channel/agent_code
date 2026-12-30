#![allow(clippy::unwrap_used, reason = "isolated test fixtures")]
//! Exercise the private launch boundary without an installed nono CLI, real
//! credentials, external services or model. Enforcement runs in a child.
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};

fn run(root: &Path, profile: Value, grants: Value, script: &str) -> Output {
    let profiles = root.join(".config/nono/profiles");
    fs::create_dir_all(&profiles).unwrap();
    fs::write(profiles.join("test.json"), profile.to_string()).unwrap();
    let work = root.join("project");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("sample"), "hello").unwrap();
    fs::write(root.join("private"), "only with a grant").unwrap();
    Command::new(env!("CARGO_BIN_EXE_agentcode"))
        .current_dir(work)
        .env_clear()
        .env("HOME", root)
        .env("PATH", "/usr/bin:/bin")
        .env("PARENT_CANARY", "not for agent")
        .env(
            "_AGENTCODE_SANDBOX_PLAN",
            json!({
                "policy":{"profile":"test"}, "grants":grants, "state":null
            })
            .to_string(),
        )
        .args(["sandbox-worker", "--", "/bin/sh", "-c", script])
        .output()
        .unwrap()
}

#[test]
fn unsupported_profile_cannot_fall_back_to_an_unrestricted_command() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(
        tmp.path(),
        json!({"unsupported_security_setting":"private-value"}),
        json!([]),
        "echo launched",
    );
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let msg = String::from_utf8_lossy(&out.stderr);
    assert!(msg.contains("nono profile"), "{msg}");
    assert!(!msg.contains("private-value"));
}

#[test]
fn installed_kernel_restricts_the_agent_and_allows_only_the_granted_file() {
    if !nono::Sandbox::is_supported() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let profile = json!({"workdir":{"access":"read"},"network":{"block":true}});
    let before = run(
        &root,
        profile.clone(),
        json!([]),
        r#"
        set -eu
        test -z "${PARENT_CANARY-}${_AGENTCODE_SANDBOX_PLAN-}"
        test "$(cat sample)" = hello
        if cat ../private 2>/dev/null; then exit 1; fi
        if (echo bad > test) 2>/dev/null; then exit 2; fi
        echo ok > "$TMPDIR/check"
    "#,
    );
    assert!(before.status.success(), "{before:?}");
    assert!(!root.join("project/test").exists());
    let grant = json!([{"kind":"read_file","resource":root.join("private")}]);
    let after = run(&root, profile, grant.clone(), "cat ../private");
    assert!(after.status.success(), "{after:?}");
    assert_eq!(after.stdout, b"only with a grant");
    let keyed = json!({"network":{"custom_credentials":{"desk":{
        "upstream":"https://example.invalid","credential_key":format!("file://{}",root.join("private").display())
    }}}});
    let conflict = run(&root, keyed, grant, "echo launched");
    assert!(!conflict.status.success());
    assert!(conflict.stdout.is_empty());
}
