//! Forks: checkpoints shared between sessions outlive the session that took
//! them, and a fork's worktree can start from the files at a checkpoint.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::PathBuf;

use ac_workspace::{CHECKPOINT_REF_ROOT, Point, Side, WorkspaceError, WorktreeRequest};
use common::{TestRepo, session, symlink, turn};
use pretty_assertions::assert_eq;

/// True when the object store holds `id`.
fn has_object(r: &TestRepo, id: &str) -> bool {
    std::process::Command::new("git")
        .current_dir(&r.root)
        .envs(r.git.env.iter().map(|(k, v)| (k, v)))
        .args(["cat-file", "-e", id])
        .status()
        .unwrap()
        .success()
}

/// Drops every unreachable object now.
fn collect_garbage(r: &TestRepo) {
    r.git(&["reflog", "expire", "--expire=now", "--all"]);
    r.git(&["gc", "-q", "--prune=now"]);
}

fn refs_of(r: &TestRepo, s: &ac_protocol::SessionId) -> Vec<String> {
    let dir = format!("{CHECKPOINT_REF_ROOT}/{}/", s.as_str());
    let out = r.git(&["for-each-ref", "--format=%(refname)", &dir]);
    out.lines().map(str::to_owned).collect()
}

#[tokio::test]
async fn shared_checkpoints_outlive_the_parent_session_and_garbage_collection() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let parent = session();
    let (t1, t2) = (turn(), turn());
    let cp0 = ws.checkpoint(&parent, &t1, Side::Before).await.unwrap();
    r.write("a.txt", "one\n");
    let cp1 = ws.checkpoint(&parent, &t1, Side::After).await.unwrap();
    ws.checkpoint(&parent, &t2, Side::Before).await.unwrap();
    r.write("a.txt", "two\n");
    let cp2 = ws.checkpoint(&parent, &t2, Side::After).await.unwrap();

    // The fork copies the first turn, and shares its two checkpoints.
    let fork = session();
    let shared = ws
        .share_checkpoints(&parent, &fork, vec![cp1.id.clone(), cp0.id.clone()])
        .await
        .unwrap();
    let mut ids: Vec<_> = shared.iter().map(|c| c.id.clone()).collect();
    ids.sort();
    let mut want = vec![cp0.id.clone(), cp1.id.clone()];
    want.sort();
    assert_eq!(ids, want);
    for c in &shared {
        assert_eq!(
            c.git_ref,
            format!("{CHECKPOINT_REF_ROOT}/{}/shared/{}", fork.as_str(), c.id)
        );
    }
    // The parent's start is shared, so it is the fork's start too.
    assert_eq!(ws.checkpoint_id(&fork, Point::Start).await.unwrap(), cp0.id);
    // Sharing again changes nothing.
    ws.share_checkpoints(&parent, &fork, vec![cp0.id.clone()])
        .await
        .unwrap();
    assert_eq!(refs_of(&r, &fork).len(), 3);

    // Ids the parent does not hold are refused, and nothing is written.
    let stranger = session();
    let other = ws
        .checkpoint(&stranger, &turn(), Side::Before)
        .await
        .unwrap();
    for bad in [
        other.id.clone(),
        "0".repeat(40),
        "HEAD".to_owned(),
        String::new(),
    ] {
        let e = ws
            .share_checkpoints(&parent, &fork, vec![cp1.id.clone(), bad.clone()])
            .await
            .unwrap_err();
        assert!(
            matches!(e, WorkspaceError::CheckpointNotFound { .. }),
            "{bad}: {e:?}"
        );
    }
    assert_eq!(refs_of(&r, &fork).len(), 3);

    // Forgetting the parent removes only the parent's refs; after garbage
    // collection the fork's checkpoints still work, and the one only the
    // parent held is gone.
    assert_eq!(ws.delete_checkpoints(&parent).await.unwrap(), 5);
    collect_garbage(&r);
    assert!(!has_object(&r, &cp2.id), "the unshared checkpoint survived");
    assert!(has_object(&r, &cp0.id) && has_object(&r, &cp1.id));

    let d = ws
        .diff(
            &fork,
            Point::Checkpoint(cp0.id.clone()),
            Point::Checkpoint(cp1.id.clone()),
            None,
        )
        .await
        .unwrap();
    let paths: Vec<_> = d.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["a.txt"]);
    let read = ws
        .read_at(&fork, Point::Checkpoint(cp1.id.clone()), "a.txt", None)
        .await
        .unwrap();
    assert_eq!(read.content, "one\n");
    let out = ws
        .revert(&fork, Point::Checkpoint(cp1.id.clone()), None)
        .await
        .unwrap();
    assert_eq!(out.files, ["a.txt"]);
    assert_eq!(r.read("a.txt"), b"one\n");
    assert!(
        ws.matches_checkpoint(&fork, Point::Checkpoint(cp1.id.clone()))
            .await
            .unwrap()
    );

    // A fork of the fork, then forgetting the middle one: the grandchild
    // still holds what it was given.
    let grandchild = session();
    ws.share_checkpoints(&fork, &grandchild, vec![cp1.id.clone()])
        .await
        .unwrap();
    // The fork's start (cp0) was not shared, so the grandchild has none.
    assert!(matches!(
        ws.checkpoint_id(&grandchild, Point::Start).await,
        Err(WorkspaceError::CheckpointNotFound { .. })
    ));
    ws.delete_checkpoints(&fork).await.unwrap();
    collect_garbage(&r);
    assert!(
        !has_object(&r, &cp0.id),
        "a checkpoint nobody holds survived"
    );
    let read = ws
        .read_at(
            &grandchild,
            Point::Checkpoint(cp1.id.clone()),
            "a.txt",
            None,
        )
        .await
        .unwrap();
    assert_eq!(read.content, "one\n");
    // The stranger was never involved.
    assert!(has_object(&r, &other.id));
}

#[tokio::test]
async fn forgetting_the_fork_keeps_the_parent() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let (parent, fork, t) = (session(), session(), turn());
    let before = ws.checkpoint(&parent, &t, Side::Before).await.unwrap();
    r.write("README.md", "changed\n");
    let after = ws.checkpoint(&parent, &t, Side::After).await.unwrap();
    ws.share_checkpoints(&parent, &fork, vec![before.id.clone(), after.id.clone()])
        .await
        .unwrap();
    assert_eq!(ws.delete_checkpoints(&fork).await.unwrap(), 3);
    collect_garbage(&r);
    assert_eq!(refs_of(&r, &parent).len(), 3);
    let c = ws.turn_changes(&parent, &t).await.unwrap();
    assert_eq!(c.files, 1);
    let read = ws
        .read_at(&parent, Point::Before(t), "README.md", None)
        .await
        .unwrap();
    assert_eq!(read.content, "hello\n");
}

#[tokio::test]
async fn a_worktree_can_start_from_the_files_at_a_checkpoint() {
    let r = TestRepo::new();
    r.write("gone.txt", "delete me\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "more"]);
    let head = r.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    // The state at the turn: an edit, a deletion, a new file and a link,
    // none of them committed.
    r.write("README.md", "edited\n");
    r.remove("gone.txt");
    r.write("dir/new.txt", "new\n");
    symlink("README.md", &r.path("link"));
    let cp = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    // Later work that the fork must not see.
    r.write("README.md", "later\n");
    r.write("later.txt", "later\n");

    let data = r.home.join("data/worktrees");
    let request = WorktreeRequest {
        name: "ses_fork".to_owned(),
        branch: None,
        base_ref: None,
    };
    let wt = ws
        .create_worktree_at(&data, request, &s, Point::Before(t.clone()))
        .await
        .unwrap();
    assert_eq!(wt.branch, "agentcode/ses_fork");
    assert_eq!(wt.base_ref, "main");
    let path = PathBuf::from(&wt.path);
    assert_eq!(std::fs::read(path.join("README.md")).unwrap(), b"edited\n");
    assert_eq!(std::fs::read(path.join("dir/new.txt")).unwrap(), b"new\n");
    assert_eq!(
        std::fs::read_link(path.join("link")).unwrap(),
        PathBuf::from("README.md")
    );
    assert!(!path.join("gone.txt").exists());
    assert!(!path.join("later.txt").exists());

    // The branch and the index are the base commit; the checkpoint's
    // changes are uncommitted, as they were where it was taken.
    assert_eq!(r.git_in(&path, &["rev-parse", "HEAD"]).trim(), head);
    r.git_in(&path, &["diff", "--cached", "--quiet"]);
    let status = r.git_in(
        &path,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    );
    let mut lines: Vec<_> = status.lines().collect();
    lines.sort();
    assert_eq!(
        lines,
        [" D gone.txt", " M README.md", "?? dir/new.txt", "?? link"]
    );

    // A checkpoint taken in the new worktree holds exactly the same files.
    let wws = r.ws_at(&path).await;
    let s2 = session();
    let first = wws.checkpoint(&s2, &turn(), Side::Before).await.unwrap();
    let tree = |c: &str| r.git(&["rev-parse", &format!("{c}^{{tree}}")]);
    assert_eq!(tree(&first.id), tree(&cp.id));
    // The main working tree is untouched.
    assert_eq!(r.read("README.md"), b"later\n");

    // An unknown checkpoint creates nothing.
    let request = WorktreeRequest {
        name: "ses_none".to_owned(),
        branch: None,
        base_ref: None,
    };
    let e = ws
        .create_worktree_at(&data, request, &s, Point::After(t))
        .await
        .unwrap_err();
    assert!(
        matches!(e, WorkspaceError::CheckpointNotFound { .. }),
        "{e:?}"
    );
    assert!(!data.join("ses_none").exists());
    assert!(!r.git(&["branch", "--list"]).contains("ses_none"));
}
