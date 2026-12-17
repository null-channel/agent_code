//! The finish workflow uses the session's real Git operation and a local bare remote.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
mod git_common;

use ac_server::ServerConfig;
use ac_server::testing::{TestClient, TestServer};
use common::{create, subscribe, types};
use git_common::{Remote, stored};
use serde_json::{Value, json};

async fn setup(r: &Remote, rule: &str) -> (TestServer, TestClient, ac_protocol::SessionId, Value) {
    let ts = r
        .server(r.limits(None))
        .server_config(ServerConfig {
            workflow_editor: true,
            config_dir: r.home.display().to_string(),
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    let current = c.request("workflow/get", json!({})).await.unwrap();
    let saved = c
        .request(
            "workflow/set",
            json!({
                "revision": current["revision"],
                "workflows": {"archive_after_push":rule,"hooks":[
                    {"on":["manual"],"commit_push_archive":true}
                ]}
            }),
        )
        .await
        .unwrap();
    assert_eq!(saved["supports_commit_push_archive"], true);
    let run = json!({
        "session_id": s.id, "index": 0, "revision": saved["revision"],
        "ticket": 0, "commit_message": "Finish the work"
    });
    (ts, c, s.id, run)
}

#[tokio::test]
async fn finish_requires_review_and_archives_with_the_successful_push() {
    let r = Remote::new();
    let (ts, mut c, sid, run) = setup(&r, "never").await;
    subscribe(&mut c, &sid, None).await;
    r.repo.write("change.txt", "one");
    let mut unreviewed = run.clone();
    unreviewed.as_object_mut().unwrap().remove("commit_message");
    assert!(c.request("workflow/run", unreviewed).await.is_err());
    assert!(!stored(&ts, &sid).await.archived);
    let result = c.request("workflow/run", run.clone()).await.unwrap();
    assert_eq!(result["pushed"], true);
    assert_eq!(result["commit"], r.remote_head("main").unwrap());
    assert_eq!(
        r.git_in(&r.bare, &["log", "-1", "--format=%s"]).trim(),
        "Finish the work"
    );
    assert!(stored(&ts, &sid).await.archived);
    let events = c.until("session.updated").await.unwrap();
    assert_eq!(types(&events), ["workspace.pushed", "session.updated"]);
    assert_eq!(
        c.request("workflow/get", json!({})).await.unwrap()["runs"][0]["status"],
        "Succeeded"
    );
    assert!(c.request("workflow/run", run).await.is_err());
}

#[tokio::test]
async fn no_new_commit_or_failed_git_step_keeps_session_open_even_with_all_pushes_rule() {
    let r = Remote::new();
    let (ts, mut c, sid, mut run) = setup(&r, "all").await;
    let initial = r.remote_head("main");
    r.repo
        .git(&["commit", "--allow-empty", "-m", "already committed"]);
    let existing = r.repo.git(&["rev-parse", "HEAD"]);
    assert!(c.request("workflow/run", run.clone()).await.is_err());
    assert!(!stored(&ts, &sid).await.archived);
    assert_eq!(r.remote_head("main"), initial);

    r.repo.write("change.txt", "work");
    r.repo.git(&["config", "commit.gpgSign", "true"]);
    r.repo.git(&["config", "gpg.program", "/bin/false"]);
    run["ticket"] = json!(1);
    assert!(c.request("workflow/run", run.clone()).await.is_err());
    assert_eq!(r.repo.git(&["rev-parse", "HEAD"]), existing);
    assert_eq!(r.remote_head("main"), initial);
    assert!(!stored(&ts, &sid).await.archived);

    r.repo.git(&["config", "commit.gpgSign", "false"]);
    r.commit_elsewhere("conflict.txt");
    let remote = r.remote_head("main");
    run["ticket"] = json!(2);
    assert!(c.request("workflow/run", run).await.is_err());
    assert_ne!(r.repo.git(&["rev-parse", "HEAD"]), existing);
    assert_eq!(r.remote_head("main"), remote);
    assert!(!stored(&ts, &sid).await.archived);
    let snapshot = c.request("workflow/get", json!({})).await.unwrap();
    assert!(
        snapshot["runs"][0]["status"]
            .as_str()
            .unwrap()
            .starts_with("Failed")
    );
}

#[tokio::test]
async fn finish_rebases_worktree_onto_main_before_archiving() {
    let r = Remote::new();
    let (ts, mut c, _, mut run) = setup(&r, "never").await;
    let session = c
        .request(
            "session/create",
            json!({
                "project_id": ts.project.id,
                "agent_id": "mock",
                "workspace": {"mode": "worktree", "branch": "finish"},
            }),
        )
        .await
        .unwrap()["session"]
        .clone();
    let sid = serde_json::from_value(session["id"].clone()).unwrap();
    run["session_id"] = session["id"].clone();
    let path = std::path::Path::new(session["workspace"]["path"].as_str().unwrap());
    std::fs::write(path.join("done.txt"), "done").unwrap();
    r.commit_elsewhere("other.txt");
    let base = r.remote_head("main").unwrap();
    let result = c.request("workflow/run", run).await.unwrap();
    assert_eq!(result["branch"], "main");
    assert_eq!(result["commit"], r.remote_head("main").unwrap());
    assert_eq!(r.git_in(path, &["rev-parse", "HEAD^"]).trim(), base);
    assert_eq!(r.remote_head("finish"), None);
    assert!(stored(&ts, &sid).await.archived);
}

#[tokio::test]
async fn finish_on_an_in_place_branch_defers_archive_until_main() {
    let r = Remote::new();
    let (ts, mut c, sid, run) = setup(&r, "never").await;
    r.repo.git(&["switch", "-c", "review"]);
    r.repo.write("change.txt", "one");
    let result = c.request("workflow/run", run).await.unwrap();
    assert_eq!(result["commit"], r.remote_head("review").unwrap());
    ts.server.run_maintenance().await;
    assert!(!stored(&ts, &sid).await.archived);
    r.repo.git(&["push", "origin", "review:main"]);
    ts.server.run_maintenance().await;
    assert!(stored(&ts, &sid).await.archived);
}
