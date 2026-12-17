//! An archive needs evidence that this session's work reached main.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
mod git_common;

use ac_server::ServerConfig;
use ac_server::config::ArchiveAfterPush;
use common::{create, run_turn, start, subscribe};
use git_common::{Remote, stored};
use serde_json::json;

#[tokio::test]
async fn published_branch_waits_for_main_across_restart_and_respects_new_local_work() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    r.repo.git(&["switch", "-c", "feature"]);
    r.repo.write("change", "review me");
    let result = c
        .request("workspace/push", json!({"session_id":s.id}))
        .await
        .unwrap();
    assert_eq!(result["branch"], "feature");
    assert_eq!(result["pushed"], true);
    assert!(!stored(&ts, &s.id).await.archived);
    let store = ts.server.store().clone();
    ts.server.shutdown().await;
    drop(c);
    drop(ts);

    let ts = r.server(r.limits(None)).store(store).start().await.unwrap();
    r.commit_elsewhere("unrelated");
    r.repo.git(&["fetch", "origin"]);
    ts.server.run_maintenance().await;
    assert!(!stored(&ts, &s.id).await.archived);

    let other = r.base.join("elsewhere");
    r.git_in(&other, &["merge", "--no-edit", "origin/feature"]);
    r.git_in(&other, &["push", "origin", "main"]);
    r.repo.git(&["fetch", "origin"]);
    r.repo.write("change", "still working");
    ts.server.run_maintenance().await;
    assert!(!stored(&ts, &s.id).await.archived);
    r.repo.write("change", "review me");
    ts.server.run_maintenance().await;
    let archived = stored(&ts, &s.id).await;
    assert!(archived.archived);
    ts.server.run_maintenance().await;
    assert_eq!(stored(&ts, &s.id).await.last_seq, archived.last_seq);
}

#[tokio::test]
async fn even_all_pushes_keeps_a_backup_visible_and_newer_turn_cancels_pending_archive() {
    let r = Remote::new();
    let mut config = ServerConfig::default();
    config.workflows.archive_after_push = ArchiveAfterPush::All;
    let ts = r
        .server(r.limits(None))
        .server_config(config)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    r.repo.git(&["switch", "-c", "backup"]);
    c.request(
        "session/set_config",
        json!({"session_id": s.id, "key": "auto_push", "value": true}),
    )
    .await
    .unwrap();
    r.repo.write("change", "backup");
    run_turn(&mut c, &s.id, "work").await;
    c.until("workspace.pushed").await.unwrap();
    assert!(r.remote_head("backup").is_some());
    assert!(!stored(&ts, &s.id).await.archived);
    run_turn(&mut c, &s.id, "follow-up").await;
    r.repo.git(&["push", "origin", "HEAD:main"]);
    ts.server.run_maintenance().await;
    assert!(!stored(&ts, &s.id).await.archived);
}

#[tokio::test]
async fn a_new_turn_returns_an_archived_chat_to_active_lists() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    r.repo.write("change", "done");
    c.request("workspace/push", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert!(stored(&ts, &s.id).await.archived);
    start(&mut c, &s.id, "script: interrupt").await;
    let list = c.request("session/list", json!({})).await.unwrap();
    assert_eq!(list["items"][0]["id"], s.id.as_str());
    assert_eq!(list["items"][0]["status"], "running");
    assert!(!stored(&ts, &s.id).await.archived);
}
