#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ErrorCode;
use ac_protocol::methods::FsSearchKind;
use ac_workspace::{
    CHECKPOINTS_CAPABILITY, GitConfig, Point, Side, Workspace, WorkspaceError, WorkspaceOptions,
    WorktreeRequest,
};
use common::{TestRepo, session, turn};

fn assert_unsupported(e: WorkspaceError) {
    assert!(
        matches!(e, WorkspaceError::CheckpointsUnavailable { .. }),
        "{e:?}"
    );
    let o = e.to_error_object();
    assert_eq!(o.code, ErrorCode::UNSUPPORTED);
    assert_eq!(
        o.data.unwrap().capability.as_deref(),
        Some(CHECKPOINTS_CAPABILITY)
    );
}

async fn check_everything_git_is_unsupported(ws: &Workspace) {
    let (s, t) = (session(), turn());
    assert!(!ws.has_checkpoints());
    assert!(ws.repo_info().is_none());
    assert_unsupported(ws.checkpoint(&s, &t, Side::Before).await.unwrap_err());
    assert_unsupported(
        ws.diff(&s, Point::Start, Point::Now, None)
            .await
            .unwrap_err(),
    );
    assert_unsupported(ws.turn_changes(&s, &t).await.unwrap_err());
    assert_unsupported(ws.revert_to_turn(&s, &t, None).await.unwrap_err());
    assert_unsupported(
        ws.read_at(&s, Point::Start, "a.txt", None)
            .await
            .unwrap_err(),
    );
    assert_unsupported(ws.delete_checkpoints(&s).await.unwrap_err());
    assert_unsupported(ws.list_worktrees().await.unwrap_err());
    assert_unsupported(
        ws.create_worktree(
            "/nonexistent",
            WorktreeRequest {
                name: "x".into(),
                branch: None,
                base_ref: None,
            },
        )
        .await
        .unwrap_err(),
    );
    assert_unsupported(
        ws.remove_worktree("/nonexistent", "/nonexistent/x", true)
            .await
            .unwrap_err(),
    );
}

#[tokio::test]
async fn a_plain_directory_has_no_checkpoints_but_files_work() {
    let r = TestRepo::plain();
    r.write("a.txt", "alpha\n");
    r.write(".gitignore", "skip.txt\n");
    r.write("skip.txt", "alpha but ignored\n");
    r.write("sub/b.txt", "beta alpha\n");
    let ws = r.ws().await;
    check_everything_git_is_unsupported(&ws).await;

    let list = ws.fs_list("").await.unwrap();
    let names: Vec<_> = list.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["sub", ".gitignore", "a.txt"]);
    assert_eq!(
        ws.fs_read("sub/b.txt", None).await.unwrap().content,
        "beta alpha\n"
    );
    let hits = ws
        .fs_search("alpha", FsSearchKind::Content, None)
        .await
        .unwrap();
    let paths: Vec<_> = hits.matches.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["a.txt", "sub/b.txt"],
        "ignore files apply outside git"
    );
    let e = ws.fs_read("../home/gitconfig", None).await.unwrap_err();
    assert!(matches!(e, WorkspaceError::PathEscapes { .. }));
}

#[tokio::test]
async fn a_missing_git_program_means_no_checkpoints() {
    let r = TestRepo::new();
    let options = WorkspaceOptions {
        git: GitConfig {
            program: r.home.join("no-such-git"),
            env: r.git.env.clone(),
        },
        ..r.options()
    };
    let ws = Workspace::open(&r.root, options).await.unwrap();
    check_everything_git_is_unsupported(&ws).await;
    assert_eq!(
        ws.fs_read("README.md", None).await.unwrap().content,
        "hello\n"
    );
}
