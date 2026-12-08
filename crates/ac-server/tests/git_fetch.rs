//! The fetch before a session (docs/machines-and-git.md section 4, choice
//! 6): a clean checkout that is only behind is fast-forwarded; anything
//! else is left alone; a failed fetch never fails the session.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

mod common;
mod git_common;

use common::*;
use git_common::Remote;
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn a_clean_checkout_that_is_behind_is_brought_up_to_date() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    r.commit_elsewhere("one.txt");
    create(&ts, &mut c, "mock").await;
    assert!(r.repo.root.join("one.txt").exists());
    // A worktree session branches after the fetch.
    r.commit_elsewhere("two.txt");
    let s = c
        .request(
            "session/create",
            json!({
                "project_id": ts.project.id,
                "agent_id": "mock",
                "workspace": {"mode": "worktree"},
            }),
        )
        .await
        .unwrap()["session"]
        .clone();
    let path = s["workspace"]["path"].as_str().unwrap().to_owned();
    assert!(std::path::Path::new(&path).join("two.txt").exists());
}

#[tokio::test(start_paused = true)]
async fn a_dirty_or_diverged_checkout_is_left_alone() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    // Dirty.
    r.commit_elsewhere("one.txt");
    r.repo.write("README.md", "mine\n");
    create(&ts, &mut c, "mock").await;
    assert!(!r.repo.root.join("one.txt").exists());
    // Diverged: a commit of its own.
    r.git_in(&r.repo.root, &["commit", "-q", "-am", "mine"]);
    create(&ts, &mut c, "mock").await;
    assert!(!r.repo.root.join("one.txt").exists());
    // The fetch itself happened.
    let behind = r.git_in(&r.repo.root, &["rev-list", "--count", "HEAD..origin/main"]);
    assert_eq!(behind.trim(), "1");
}

#[tokio::test(start_paused = true)]
async fn fetch_can_be_turned_off() {
    let r = Remote::new();
    let mut limits = r.limits(None);
    limits.projects.fetch = false;
    let ts = r.server(limits).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    r.commit_elsewhere("one.txt");
    create(&ts, &mut c, "mock").await;
    assert!(!r.repo.root.join("one.txt").exists());
    let behind = r.git_in(&r.repo.root, &["rev-list", "--count", "HEAD..origin/main"]);
    assert_eq!(behind.trim(), "0");
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_remote_never_fails_the_session() {
    let r = Remote::new();
    r.git_in(
        &r.repo.root,
        &[
            "remote",
            "set-url",
            "origin",
            "/nonexistent/agentcode/origin.git",
        ],
    );
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "hello").await;
}
