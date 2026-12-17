//! A fork keeps the checkpoints its copied turns name: deleting the parent
//! session, even followed by git garbage collection, leaves the fork's
//! diffs, reverts and reads working. A worktree fork starts from the files
//! of the turn it forks at.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use crate::common::git::Repo;
use crate::common::*;
use ac_protocol::model::{Session, Turn};
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{SessionId, TurnId};
use ac_server::testing::TestClient;
use serde_json::{Value, json};

/// Runs a turn during which `change` edits the files, as an agent would.
async fn turn_with(c: &mut TestClient, sid: &SessionId, change: impl FnOnce()) -> TurnId {
    let tid = start(c, sid, "script: interrupt").await;
    change();
    c.request("turn/interrupt", json!({"session_id": sid}))
        .await
        .unwrap();
    c.until("turn.completed").await.unwrap();
    tid
}

async fn turns(c: &mut TestClient, sid: &SessionId) -> Vec<Turn> {
    let SessionSubscribeResult::Snapshot(s) = subscribe(c, sid, None).await else {
        panic!("expected a snapshot")
    };
    s.turns
}

async fn fork(c: &mut TestClient, sid: &SessionId, at: &TurnId) -> Session {
    let r = c
        .request("session/fork", json!({"session_id": sid, "turn_id": at}))
        .await
        .unwrap();
    serde_json::from_value(r["session"].clone()).unwrap()
}

/// Drops every unreachable object now.
fn collect_garbage(repo: &Repo) {
    repo.git(&["reflog", "expire", "--expire=now", "--all"]);
    repo.git(&["gc", "-q", "--prune=now"]);
}

fn read(dir: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(rel)).ok()
}

/// Deletes the parent, collects garbage, then checks diff, read and
/// revert on the fork's copy of `parent_turn` (index `index`).
async fn check_fork_survives_parent(
    repo: &Repo,
    c: &mut TestClient,
    parent: &SessionId,
    fork: &Session,
    index: u32,
    dir: &Path,
    changed: &[&str],
) {
    c.request("session/delete", json!({"session_id": parent}))
        .await
        .unwrap();
    collect_garbage(repo);

    let copied = turns(c, &fork.id).await;
    let t = copied.iter().find(|t| t.index == index).unwrap().id.clone();
    let d = c
        .request(
            "workspace/diff",
            json!({"session_id": fork.id, "from": t, "to": t}),
        )
        .await
        .unwrap();
    let paths: Vec<&str> = d["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, changed, "{d}");
    let r = c
        .request(
            "fs/read",
            json!({"session_id": fork.id, "path": "README.md", "at": t}),
        )
        .await
        .unwrap();
    assert_eq!(r["content"], "one\n");
    // Back to before the copied turn: the files as they were then.
    let rv: Value = c
        .request(
            "workspace/revert",
            json!({"session_id": fork.id, "to_turn": t, "files_only": true}),
        )
        .await
        .unwrap();
    assert_eq!(rv["files"], json!(changed), "{rv}");
    assert_eq!(read(dir, "README.md").unwrap(), "hello\n");
}

#[tokio::test(start_paused = true)]
async fn an_in_place_fork_keeps_its_checkpoints_after_the_parent_is_deleted() {
    let repo = Repo::new();
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let t1 = turn_with(&mut c, &s.id, || repo.write("README.md", "one\n")).await;
    turn_with(&mut c, &s.id, || repo.write("README.md", "two\n")).await;
    let f = fork(&mut c, &s.id, &t1).await;
    assert_eq!(f.workspace.path(), Some(repo.root.to_str().unwrap()));
    let root = repo.root.clone();
    check_fork_survives_parent(&repo, &mut c, &s.id, &f, 0, &root, &["README.md"]).await;
}

#[tokio::test(start_paused = true)]
async fn a_worktree_fork_starts_from_the_forked_turn_and_outlives_its_parent() {
    let repo = Repo::new();
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let r = c
        .request(
            "session/create",
            json!({"project_id": ts.project.id, "agent_id": "mock", "workspace": {"mode": "worktree"}}),
        )
        .await
        .unwrap();
    let s: Session = serde_json::from_value(r["session"].clone()).unwrap();
    subscribe(&mut c, &s.id, None).await;
    let wt = PathBuf::from(s.workspace.path().unwrap());
    let t1 = turn_with(&mut c, &s.id, || {
        std::fs::write(wt.join("README.md"), "one\n").unwrap();
        std::fs::write(wt.join("new.txt"), "added\n").unwrap();
    })
    .await;
    turn_with(&mut c, &s.id, || {
        std::fs::write(wt.join("README.md"), "two\n").unwrap();
    })
    .await;

    let f = fork(&mut c, &s.id, &t1).await;
    let fork_dir = PathBuf::from(f.workspace.path().unwrap());
    assert_ne!(fork_dir, wt);
    assert!(fork_dir.starts_with(repo.data.join("worktrees")));
    // The files of the first turn, not the base and not the parent's now.
    assert_eq!(read(&fork_dir, "README.md").unwrap(), "one\n");
    assert_eq!(read(&fork_dir, "new.txt").unwrap(), "added\n");
    assert_eq!(read(&wt, "README.md").unwrap(), "two\n");
    // The project's checkout is untouched.
    assert_eq!(repo.read("README.md").unwrap(), "hello\n");

    // The revert below restores README.md and removes new.txt.
    let changed = ["README.md", "new.txt"];
    check_fork_survives_parent(&repo, &mut c, &s.id, &f, 0, &fork_dir, &changed).await;
    assert!(read(&fork_dir, "new.txt").is_none());
}
