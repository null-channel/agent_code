#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ErrorCode;
use ac_workspace::{Point, Side, WorkspaceError, WorktreeRequest};
use common::{TestRepo, session, turn};
use pretty_assertions::assert_eq;

fn req(name: &str) -> WorktreeRequest {
    WorktreeRequest {
        name: name.to_owned(),
        branch: None,
        base_ref: None,
    }
}

#[tokio::test]
async fn worktree_lifecycle() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let data = r.home.join("data/worktrees");

    let wt = ws.create_worktree(&data, req("ses_one")).await.unwrap();
    assert_eq!(wt.branch, "agentcode/ses_one");
    assert_eq!(wt.base_ref, "main");
    let wt_path = std::path::PathBuf::from(&wt.path);
    assert_eq!(wt_path, data.canonicalize().unwrap().join("ses_one"));
    assert_eq!(
        std::fs::read(wt_path.join("README.md")).unwrap(),
        b"hello\n"
    );
    // The main working tree is untouched apart from the new branch.
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    assert_eq!(
        r.git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"]),
        ""
    );

    let list = ws.list_worktrees().await.unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].main);
    assert_eq!(list[0].branch.as_deref(), Some("main"));
    assert_eq!(list[1].path, wt_path);
    assert_eq!(list[1].branch.as_deref(), Some("agentcode/ses_one"));
    assert!(!list[1].main && !list[1].locked && !list[1].prunable);

    // A session works in the worktree: checkpoints and diffs there.
    let wws = r.ws_at(&wt_path).await;
    let s = session();
    let t = turn();
    wws.checkpoint(&s, &t, Side::Before).await.unwrap();
    std::fs::write(wt_path.join("new.txt"), "in the worktree\n").unwrap();
    wws.checkpoint(&s, &t, Side::After).await.unwrap();
    let d = wws
        .diff(&s, Point::Start, Point::After(t), None)
        .await
        .unwrap();
    assert_eq!(d.files.len(), 1);
    assert!(!r.exists("new.txt"));

    // Dirty: refused without force.
    let err = ws.remove_worktree(&wt_path, false).await.unwrap_err();
    assert!(matches!(err, WorkspaceError::WorktreeDirty(_)), "{err:?}");
    assert_eq!(err.to_error_object().code, ErrorCode::CONFLICT);
    std::fs::remove_file(wt_path.join("new.txt")).unwrap();

    // Clean, no commits of its own: worktree and branch both go.
    let removed = ws.remove_worktree(&wt_path, false).await.unwrap();
    assert_eq!(removed.branch.as_deref(), Some("agentcode/ses_one"));
    assert!(removed.branch_deleted);
    assert!(!wt_path.exists());
    assert!(!r.git(&["branch", "--list"]).contains("agentcode"));
    assert_eq!(ws.list_worktrees().await.unwrap().len(), 1);

    let err = ws.remove_worktree(&wt_path, false).await.unwrap_err();
    assert!(
        matches!(err, WorkspaceError::WorktreeNotFound(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_branch_with_its_own_commits_is_kept() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let data = r.home.join("wt");
    let wt = ws
        .create_worktree(
            &data,
            WorktreeRequest {
                name: "feature".into(),
                branch: Some("feat/x".into()),
                base_ref: Some("main".into()),
            },
        )
        .await
        .unwrap();
    let p = std::path::PathBuf::from(&wt.path);
    std::fs::write(p.join("x.txt"), "x\n").unwrap();
    r.git_in(&p, &["add", "-A"]);
    r.git_in(&p, &["commit", "-q", "-m", "work"]);
    std::fs::write(p.join("scratch.txt"), "untracked\n").unwrap();
    // Force removes a dirty worktree.
    let removed = ws.remove_worktree(&p, true).await.unwrap();
    assert!(!removed.branch_deleted);
    assert!(r.git(&["branch", "--list", "feat/x"]).contains("feat/x"));
}

#[tokio::test]
async fn bad_requests_are_refused() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let data = r.home.join("wt");
    let field = |e: WorkspaceError| e.to_error_object().data.unwrap().field.unwrap();

    let e = ws
        .create_worktree(&data, req("../escape"))
        .await
        .unwrap_err();
    assert_eq!(field(e), "workspace.name");
    let mut bad_branch = req("a");
    bad_branch.branch = Some("bad..branch".into());
    let e = ws.create_worktree(&data, bad_branch).await.unwrap_err();
    assert_eq!(field(e), "workspace.branch");
    let mut bad_base = req("b");
    bad_base.base_ref = Some("no-such-ref".into());
    let e = ws.create_worktree(&data, bad_base).await.unwrap_err();
    assert_eq!(field(e), "workspace.base_ref");
    let mut existing = req("c");
    existing.branch = Some("main".into());
    let e = ws.create_worktree(&data, existing).await.unwrap_err();
    assert!(matches!(e, WorkspaceError::AlreadyExists(_)), "{e:?}");

    ws.create_worktree(&data, req("d")).await.unwrap();
    let mut same_dir = req("d");
    same_dir.branch = Some("other".into());
    let e = ws.create_worktree(&data, same_dir).await.unwrap_err();
    assert!(matches!(e, WorkspaceError::AlreadyExists(_)), "{e:?}");

    let e = ws.remove_worktree(&r.root, true).await.unwrap_err();
    assert_eq!(field(e), "path");
}
