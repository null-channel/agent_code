//! Scoped file access never exposes git's own files: not the root `.git`,
//! not a nested repository's or a submodule's `.git`, and not through a
//! symbolic link.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ErrorCode;
use ac_protocol::methods::FsSearchKind;
use ac_workspace::{Point, Side, WorkspaceError};
use common::{TestRepo, session, symlink, turn};
use pretty_assertions::assert_eq;

const TOKEN: &str = "ghp_secretTOKENvalue";

fn assert_refused(e: &WorkspaceError, path: &str) {
    assert!(
        matches!(e, WorkspaceError::PathInGitDir { .. }),
        "{path}: {e:?}"
    );
    let o = e.to_error_object();
    assert_eq!(o.code, ErrorCode::INVALID_PARAMS, "{path}");
    assert_eq!(o.data.unwrap().field.as_deref(), Some("path"), "{path}");
}

fn setup(r: &TestRepo) {
    r.git(&[
        "remote",
        "add",
        "origin",
        &format!("https://user:{TOKEN}@example.invalid/x.git"),
    ]);
    // A nested repository with its own `.git` directory.
    r.write("nested/file.txt", "nested\n");
    r.git_in(&r.path("nested"), &["init", "-q", "-b", "main"]);
    r.git_in(
        &r.path("nested"),
        &["config", "remote.origin.url", &format!("https://{TOKEN}@x")],
    );
    // A submodule-style or linked-worktree-style `.git` file.
    r.write("module/.git", "gitdir: ../.git/modules/module\n");
    r.write("module/code.rs", "fn m() {}\n");
    symlink(".git", &r.path("link-to-git"));
    symlink(".git/config", &r.path("link-to-config"));
    symlink("../.git", &r.path("module/up"));
}

#[tokio::test]
async fn git_directories_are_refused_in_list_and_read() {
    let r = TestRepo::new();
    setup(&r);
    let ws = r.ws().await;
    let abs = r.path(".git/config").to_string_lossy().into_owned();
    for p in [
        ".git",
        ".git/",
        ".git/config",
        "./.git/config",
        "src/../.git/config",
        abs.as_str(),
        "nested/.git",
        "nested/.git/config",
        "module/.git",
        "link-to-git",
        "link-to-git/config",
        "link-to-config",
        "module/up/config",
        ".GIT/config",
    ] {
        let e = ws.fs_read(p, None).await.unwrap_err();
        assert_refused(&e, p);
    }
    for p in [
        ".git",
        ".git/refs",
        "nested/.git",
        "link-to-git",
        "module/up",
    ] {
        let e = ws.fs_list(p).await.unwrap_err();
        assert_refused(&e, p);
    }
    // Listings leave `.git` out, at the root and nested.
    let names = |l: ac_protocol::methods::FsListResult| {
        l.entries.into_iter().map(|e| e.name).collect::<Vec<_>>()
    };
    assert!(!names(ws.fs_list("").await.unwrap()).contains(&".git".to_owned()));
    assert_eq!(names(ws.fs_list("nested").await.unwrap()), ["file.txt"]);
    assert_eq!(
        names(ws.fs_list("module").await.unwrap()),
        ["code.rs", "up"]
    );
    // Ordinary paths still work.
    assert_eq!(
        ws.fs_read("module/code.rs", None).await.unwrap().content,
        "fn m() {}\n"
    );
}

#[tokio::test]
async fn search_never_reaches_git_directories() {
    let r = TestRepo::new();
    setup(&r);
    let ws = r.ws().await;
    let hits = ws
        .fs_search(TOKEN, FsSearchKind::Content, None)
        .await
        .unwrap();
    assert_eq!(hits.matches, vec![]);
    let files = ws
        .fs_search("config", FsSearchKind::Files, Some(1000))
        .await
        .unwrap();
    assert!(
        files
            .matches
            .iter()
            .all(|m| !m.path.split('/').any(|c| c == ".git")),
        "{files:?}"
    );
    let files = ws
        .fs_search("HEAD", FsSearchKind::Files, None)
        .await
        .unwrap();
    assert_eq!(files.matches, vec![]);
}

#[tokio::test]
async fn reading_at_a_checkpoint_refuses_git_paths() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let e = ws
        .read_at(&s, Point::Before(t), ".git/config", None)
        .await
        .unwrap_err();
    assert_refused(&e, ".git/config");
}
