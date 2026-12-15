//! User workflow configuration and live events through the mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use ac_protocol::events::{EVENTS, Event, names};
use ac_server::ServerConfig;
use ac_server::config::{ArchiveAfterPush, ConfigPaths, ProjectFileLimits, load, read_project};
use ac_server::testing::TestServer;
use common::*;
use serde_json::json;

fn paths(dir: &Path) -> ConfigPaths {
    ConfigPaths {
        config_dir: dir.to_owned(),
        data_dir: dir.join("data"),
    }
}

async fn server(dir: &Path, text: &str) -> TestServer {
    let paths = paths(dir);
    fs::write(paths.config_file(), text).unwrap();
    let config = load(paths).unwrap();
    assert!(!config.other.contains_key("workflows"));
    TestServer::builder()
        .server_config(ServerConfig {
            config_dir: dir.display().to_string(),
            workflows: config.workflows,
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap()
}

#[test]
fn hooks_are_user_only_and_validate_names_against_the_protocol() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths(tmp.path());
    let config = load(paths.clone()).unwrap();
    assert_eq!(
        config.workflows.archive_after_push,
        ArchiveAfterPush::CommitAndPush
    );
    for event in EVENTS {
        let text = format!(
            r#"
[workflows]
archive_after_push = "never"
[[workflows.hooks]]
on = ["{}"]
command = ["/bin/true"]
"#,
            event.name
        );
        fs::write(paths.config_file(), &text).unwrap();
        let result = load(paths.clone());
        if event.name == names::SYNC_LOST {
            assert!(result.is_err());
        } else {
            assert_eq!(
                result.unwrap().workflows.archive_after_push,
                ArchiveAfterPush::Never
            );
        }
    }
    for bad in [
        "archive_after_push = 'maybe'",
        "extra = true",
        "hooks = [{on = [], command = ['/bin/true']}]",
        "hooks = [{on = ['typo'], command = ['/bin/true']}]",
        "hooks = [{on = ['*'], command = []}]",
        "hooks = [{on = ['*'], command = ['./tool']}]",
        "hooks = [{on = ['*'], command = ['/bin/true'], timeout_secs = 0}]",
        "hooks = [{on = ['*'], command = ['/bin/true'], when = { foo = 1 }}]",
        "hooks = [{on = ['*'], command = ['/bin/true'], typo = false}]",
    ] {
        fs::write(paths.config_file(), format!("[workflows]\n{bad}")).unwrap();
        let error = load(paths.clone()).unwrap_err().to_string();
        assert!(
            error.contains("config.toml") && error.contains("workflows"),
            "{error}"
        );
    }
    let project = tmp.path().join("repo");
    fs::create_dir_all(project.join(".agentcode")).unwrap();
    fs::write(
        project.join(".agentcode/config.toml"),
        "[[workflows.hooks]]\non=['*']\ncommand=['/bin/true']",
    )
    .unwrap();
    let config = read_project(&project, ProjectFileLimits::default(), &Default::default());
    assert!(
        config
            .problems
            .iter()
            .any(|p| p.key.as_deref() == Some("workflows"))
    );
}

async fn wait_for(path: &Path) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("waiting for {}", path.display()));
}

#[tokio::test]
async fn hooks_see_live_events_once_in_order_and_can_filter_by_payload() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("record.sh"), r#"
set -eu
cat >> events
if [ "$AGENTCODE_EVENT" = "session.deleted" ]; then
    printf '%s\n' "$AGENTCODE_SESSION_ID" "$AGENTCODE_PROJECT_ID" "$AGENTCODE_AGENT_ID" "$AGENTCODE_WORKSPACE" > context
    touch done
fi
"#).unwrap();
    let ts = server(
        dir,
        r#"
[[workflows.hooks]]
on = ["*"]
command = ["/bin/sh", "record.sh"]

[[workflows.hooks]]
on = ["turn.completed"]
when = { "/data/turn/status" = "completed" }
command = ["/bin/sh", "-c", "cat >> completed && touch filtered"]
"#,
    )
    .await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let mut watcher = ts.client().await.unwrap();
    subscribe(&mut watcher, &s.id, None).await;
    run_turn(&mut c, &s.id, "script: fail").await;
    let live = run_turn(&mut c, &s.id, "script: command").await;
    let completed = turn_completed(&live);
    subscribe(&mut watcher, &s.id, Some(0)).await;
    c.request("session/delete", json!({"session_id": s.id}))
        .await
        .unwrap();
    wait_for(&dir.join("done")).await;
    wait_for(&dir.join("filtered")).await;
    let events: Vec<Event> = fs::read_to_string(dir.join("events"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let tags = types(&events);
    assert_eq!(tags.iter().filter(|&&t| t == "turn.started").count(), 2);
    assert_eq!(tags.iter().filter(|&&t| t == "turn.completed").count(), 2);
    assert!(tags.contains(&"session.created") && tags.contains(&"session.changed"));
    assert!(tags.contains(&"item.delta"));
    assert_eq!(tags.last(), Some(&"session.deleted"));
    assert_gapless(&events);
    let matched: Event = serde_json::from_slice(&fs::read(dir.join("completed")).unwrap()).unwrap();
    assert_eq!(turn_completed(&[matched]), completed);
    let context = fs::read_to_string(dir.join("context")).unwrap();
    assert_eq!(
        context.lines().collect::<Vec<_>>(),
        [
            s.id.as_str(),
            s.project_id.as_str(),
            "mock",
            s.workspace.path().unwrap()
        ]
    );
}

#[tokio::test]
async fn a_stuck_hook_is_timed_out_and_the_next_event_still_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("slow.sh"),
        r#"
if [ "$AGENTCODE_EVENT" = "session.created" ]; then
    touch started
    sleep 60
else
    touch next
fi
"#,
    )
    .unwrap();
    let ts = server(
        dir,
        r#"
[[workflows.hooks]]
on = ["session.created", "session.deleted"]
command = ["/bin/sh", "slow.sh"]
timeout_secs = 1
"#,
    )
    .await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    wait_for(&dir.join("started")).await;
    c.request("session/delete", json!({"session_id": s.id}))
        .await
        .unwrap();
    wait_for(&dir.join("next")).await;
}
