//! User workflow configuration and live events through the mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::common::*;
use ac_protocol::events::{EVENTS, Event, names};
use ac_server::ServerConfig;
use ac_server::config::{ArchiveAfterPush, ConfigPaths, ProjectFileLimits, load, read_project};
use ac_server::testing::TestServer;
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
            workflow_editor: true,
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
    assert_eq!(
        c.request("workflow/activity", json!({})).await.unwrap(),
        json!({"sessions":{(s.id.as_str()): {"running":1,"queued":0}}})
    );
    c.request("session/delete", json!({"session_id": s.id}))
        .await
        .unwrap();
    wait_for(&dir.join("next")).await;
}

#[tokio::test]
async fn editor_requires_admin_and_rejects_stale_or_invalid_writes() {
    use ac_protocol::ErrorCode;
    let tmp = tempfile::tempdir().unwrap();
    let initial = "# other settings\n[server]\nname = 'desk' # keep this\n";
    let ts = server(tmp.path(), initial).await;
    let mut admin = ts.client().await.unwrap();
    let token = admin
        .request(
            "auth/token/create",
            json!({"name":"reader","scopes":["read","operate"]}),
        )
        .await
        .unwrap();
    let mut other = ts.raw_client(ac_server::PeerInfo::network(None));
    other.initialize(token["secret"].as_str()).await.unwrap();
    for method in [
        "workflow/activity",
        "workflow/get",
        "workflow/set",
        "workflow/run",
    ] {
        let e = other.request(method, json!({})).await.unwrap_err();
        assert_eq!(e.rpc().unwrap().code, ErrorCode::FORBIDDEN);
    }
    let first = admin.request("workflow/get", json!({})).await.unwrap();
    assert_eq!(first["workflows"]["archive_after_push"], "commit_and_push");
    for hook in [
        json!({"on":["manual"],"command":["relative"]}),
        json!({"on":["*"],"commit_push_archive":true}),
        json!({"on":["manual"],"commit_push_archive":true,"command":["/bin/true"]}),
        json!({"on":["manual"],"commit_push_archive":true,"archive":true}),
        json!({"on":["manual"],"command":["/bin/true"],"workspace":true}),
        json!({"on":["*"],"archive":true}),
        json!({"on":["turn.completed"],"archive":true}),
    ] {
        let err = admin
            .request(
                "workflow/set",
                json!({"revision": first["revision"],"workflows":{"hooks":[hook]}}),
            )
            .await
            .unwrap_err();
        assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_PARAMS);
    }
    let change = json!({"revision":first["revision"],"workflows":{"archive_after_push":"never","hooks":[
        {"on":["request.opened"],"command":["/bin/true"],"disabled":true}
    ]}});
    let updated = admin.request("workflow/set", change.clone()).await.unwrap();
    assert_eq!(
        admin
            .request("workflow/set", change)
            .await
            .unwrap_err()
            .rpc()
            .unwrap()
            .code,
        ErrorCode::CONFLICT
    );
    let file = tmp.path().join("config.toml");
    let saved = fs::read_to_string(&file).unwrap();
    assert!(saved.contains(initial), "{saved}");
    let config = load(paths(tmp.path())).unwrap();
    assert_eq!(
        serde_json::to_value(config.workflows).unwrap(),
        updated["workflows"]
    );
    fs::write(&file, "[workflows]\narchive_after_push = 'all'").unwrap();
    let err = admin
        .request(
            "workflow/set",
            json!({"revision":updated["revision"],"workflows":{}}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::CONFLICT);
    assert_eq!(
        load(paths(tmp.path()))
            .unwrap()
            .workflows
            .archive_after_push,
        ArchiveAfterPush::All
    );
}

async fn wait_status(c: &mut ac_server::testing::TestClient, index: usize, text: &str) {
    let mut latest = serde_json::Value::Null;
    for _ in 0..300 {
        latest =
            c.request("workflow/get", json!({})).await.unwrap()["runs"][index]["status"].clone();
        if latest.as_str().is_some_and(|s| s.contains(text)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waiting for {text}, last status {latest}");
}

#[tokio::test]
async fn editor_applies_live_and_runs_ordered_steps_in_the_trusted_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let ts = TestServer::builder()
        .project_root(repo.display().to_string())
        .server_config(ServerConfig {
            workflow_editor: true,
            config_dir: tmp.path().display().to_string(),
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let current = c.request("workflow/get", json!({})).await.unwrap();
    let saved = c.request("workflow/set",json!({"revision":current["revision"],"workflows":{"hooks":[
        {"on":["turn.completed"],"when":{"/data/turn/status":"completed"},"project_id":s.project_id,
         "workspace":true,"command":["/bin/sh","-c","echo test >> ran"],
         "next_commands":[["/bin/sh","-c","grep test ran && echo done >> ran"]],"archive":true},
        {"on":["manual"],"command":["/bin/false"],"next_commands":[["/bin/sh","-c","touch skipped"]],"archive":true}
    ]}})).await.unwrap();
    let run = json!({"revision":saved["revision"], "session_id":s.id,"index":1,"ticket":0});
    c.request("workflow/run", run.clone()).await.unwrap();
    assert!(c.request("workflow/run", run).await.is_err());
    wait_status(&mut c, 1, "Failed").await;
    assert!(!tmp.path().join("skipped").exists());
    run_turn(&mut c, &s.id, "script: command").await;
    wait_status(&mut c, 0, "not trusted").await;
    assert!(!repo.join("ran").exists());
    assert_eq!(
        c.request("session/get", json!({"session_id":s.id}))
            .await
            .unwrap()["session"]["archived"],
        false
    );
    c.request(
        "project/trust",
        json!({"project_id":s.project_id,"trusted":true}),
    )
    .await
    .unwrap();
    run_turn(&mut c, &s.id, "script: fail").await;
    run_turn(&mut c, &s.id, "script: command").await;
    wait_status(&mut c, 0, "Succeeded").await;
    assert_eq!(
        fs::read_to_string(repo.join("ran")).unwrap(),
        "test\ndone\n"
    );
    assert_eq!(
        c.request("session/get", json!({"session_id":s.id}))
            .await
            .unwrap()["session"]["archived"],
        true
    );
}

#[tokio::test]
async fn manual_archive_skips_a_session_changed_during_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    let ts = server(
        tmp.path(),
        r#"
[[workflows.hooks]]
on = ["manual"]
command = ["/bin/sh", "-c", "touch started && while [ ! -f done ]; do sleep 0.05; done"]
archive = true
[[workflows.hooks]]
on = ["manual"]
archive = true
"#,
    )
    .await;
    let mut c = ts.raw_client(ac_server::PeerInfo::trusted_local());
    let init = c
        .request(
            "initialize",
            json!({"protocol":1,"client":{"name":"editor","version":"1","kind":"web"}}),
        )
        .await
        .unwrap();
    assert_eq!(init["capabilities"]["workflows"], true);
    assert_eq!(init["capabilities"]["workflow_activity"], true);
    let session = create(&ts, &mut c, "mock").await;
    let settings = c.request("workflow/get", json!({})).await.unwrap();
    let request = |index: usize| json!({"revision":settings["revision"],"session_id":session.id,"ticket":0,"index":index});
    c.request("workflow/run", request(0)).await.unwrap();
    wait_for(&tmp.path().join("started")).await;
    c.request(
        "session/update",
        json!({"session_id":session.id,"title":"still working"}),
    )
    .await
    .unwrap();
    fs::write(tmp.path().join("done"), "").unwrap();
    wait_status(&mut c, 0, "skipped archive").await;
    let params = json!({"session_id":session.id});
    assert_eq!(
        c.request("session/get", params.clone()).await.unwrap()["session"]["archived"],
        false
    );
    c.request("workflow/run", request(1)).await.unwrap();
    wait_status(&mut c, 1, "Succeeded").await;
    assert_eq!(
        c.request("session/get", params).await.unwrap()["session"]["archived"],
        true
    );
}

#[tokio::test]
async fn successful_turn_hook_leaves_git_session_active() {
    let repo = crate::common::git::Repo::new();
    let ts = repo
        .server()
        .server_config(ServerConfig {
            workflow_editor: true,
            workflows: serde_json::from_value(json!({"hooks":[{
                "on":["turn.completed"], "when":{"/data/turn/status":"completed"}, "archive":true
            }]}))
            .unwrap(),
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let session = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &session.id, None).await;
    run_turn(&mut c, &session.id, "first draft").await;
    wait_status(&mut c, 0, "Skipped archive").await;
    assert!(
        !ts.server
            .store()
            .session(session.id)
            .await
            .unwrap()
            .unwrap()
            .archived
    );
}
