//! How git is run: the minimum version, a failing child, and an inherited
//! environment that must not change what git does.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use ac_protocol::ErrorCode;
use ac_workspace::{
    FsLimits, GitConfig, MIN_GIT_VERSION, Point, Side, Workspace, WorkspaceError, WorkspaceOptions,
};
use common::{TestRepo, session, turn};
use pretty_assertions::assert_eq;

/// Writes an executable shell script standing in for git.
fn fake_git(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn options_with_program(r: &TestRepo, program: PathBuf) -> WorkspaceOptions {
    let mut o = r.options();
    o.git.program = program;
    o
}

#[tokio::test]
async fn git_older_than_the_minimum_is_named_in_the_error() {
    let r = TestRepo::new();
    let old = fake_git(
        &r.home,
        "old-git",
        r#"case "$*" in *--version*) echo "git version 2.30.2"; exit 0;; esac
exec git "$@""#,
    );
    let ws = Workspace::open(&r.root, options_with_program(&r, old))
        .await
        .unwrap();
    assert!(!ws.has_checkpoints());
    let e = ws
        .checkpoint(&session(), &turn(), Side::Before)
        .await
        .unwrap_err();
    let (major, minor) = MIN_GIT_VERSION;
    let msg = e.to_string();
    assert!(
        msg.contains("2.30") && msg.contains(&format!("{major}.{minor} or newer")),
        "{msg}"
    );
    assert!(matches!(e, WorkspaceError::CheckpointsUnavailable { .. }));
    assert_eq!(e.to_error_object().code, ErrorCode::UNSUPPORTED);
    // File access does not need git.
    assert!(ws.fs_read("README.md", None).await.is_ok());

    // The real git on this machine is new enough.
    assert!(r.ws().await.has_checkpoints());
}

/// A `cat-file` that fails after writing part of a blob, or that writes too
/// little, never passes for the whole file.
#[tokio::test]
async fn a_blob_read_cut_short_is_an_error() {
    let r = TestRepo::new();
    r.write("file.txt", "the whole content of the file\n");
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let full = ws
        .read_at(&s, Point::Before(t.clone()), "file.txt", None)
        .await
        .unwrap();
    assert_eq!(full.content, "the whole content of the file\n");

    for (name, exit) in [("fails", 1), ("short", 0)] {
        let program = fake_git(
            &r.home,
            name,
            &format!(
                r#"for a in "$@"; do
  if [ "$a" = blob ]; then printf 'the whole'; exit {exit}; fi
done
exec git "$@""#
            ),
        );
        let ws = Workspace::open(&r.root, options_with_program(&r, program))
            .await
            .unwrap();
        let e = ws
            .read_at(&s, Point::Before(t.clone()), "file.txt", None)
            .await
            .unwrap_err();
        assert!(matches!(e, WorkspaceError::Git(_)), "{name}: {e:?}");
        assert_eq!(e.to_error_object().code, ErrorCode::INTERNAL_ERROR);
    }
}

/// Each way of passing configuration through the environment, plus the
/// global and system files, is tried in a child process of this test
/// binary (changing this process's environment is not allowed). Each one
/// would ignore `x.txt` if git honoured it.
#[test]
fn inherited_configuration_does_not_reach_git() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let excludes = base.join("excludes");
    std::fs::write(&excludes, "x.txt\n").unwrap();
    let config = base.join("hostile-config");
    std::fs::write(
        &config,
        format!("[core]\n\texcludesFile = {}\n", excludes.display()),
    )
    .unwrap();
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".config/git")).unwrap();
    std::fs::copy(&config, home.join(".gitconfig")).unwrap();
    std::fs::copy(&config, home.join(".config/git/config")).unwrap();
    let ex = excludes.to_str().unwrap();
    let params = format!("'core.excludesfile'='{ex}'");
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("parameters", vec![("GIT_CONFIG_PARAMETERS", &params)]),
        (
            "count",
            vec![
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "core.excludesFile"),
                ("GIT_CONFIG_VALUE_0", ex),
            ],
        ),
        (
            "global",
            vec![("GIT_CONFIG_GLOBAL", config.to_str().unwrap())],
        ),
        ("home", vec![("HOME", home.to_str().unwrap())]),
        (
            "system",
            vec![("GIT_CONFIG_SYSTEM", config.to_str().unwrap())],
        ),
        ("config", vec![("GIT_CONFIG", config.to_str().unwrap())]),
        (
            "redirects",
            vec![
                ("GIT_DIR", "/nonexistent"),
                ("GIT_WORK_TREE", "/nonexistent"),
                ("GIT_INDEX_FILE", "/nonexistent/index"),
            ],
        ),
    ];
    let exe = std::env::current_exe().unwrap();
    for (name, env) in cases {
        let mut cmd = Command::new(&exe);
        cmd.args([
            "--exact",
            "inherited_configuration_child",
            "--test-threads=1",
        ])
        .env("AC_WORKSPACE_HOSTILE_ENV", name)
        .env_remove("GIT_CONFIG_NOSYSTEM")
        .env("XDG_CONFIG_HOME", home.join(".config"));
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{name}: {text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// Run by [`inherited_configuration_does_not_reach_git`] with a hostile
/// environment; does nothing otherwise.
#[tokio::test]
async fn inherited_configuration_child() {
    let Ok(case) = std::env::var("AC_WORKSPACE_HOSTILE_ENV") else {
        return;
    };
    let r = TestRepo::new();
    r.write("x.txt", "must be in the checkpoint\n");
    let options = WorkspaceOptions {
        git: GitConfig::default(),
        fs: FsLimits {
            global_gitignore: false,
            ..FsLimits::default()
        },
    };
    let ws = Workspace::open(&r.root, options).await.unwrap();
    assert!(ws.has_checkpoints(), "{case}");
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let read = ws
        .read_at(&s, Point::Before(t), "x.txt", None)
        .await
        .unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(read.content, "must be in the checkpoint\n", "{case}");
}
