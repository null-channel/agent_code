//! Names from the repository or from a caller that git could read as an
//! option or as revision syntax: file names beginning with a dash or holding
//! `~`, `^{...}`, `@{...}`, `..`, `:` or pathspec magic, branch and base ref
//! names, and checkpoint ids that are also ref names.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_workspace::{Point, Side, WorkspaceError, WorktreeRequest};
use common::{TestRepo, session, turn};
use pretty_assertions::assert_eq;

/// File names that mean something else to git as an argument.
const NAMES: &[&str] = &[
    "-x",
    "--output=pwned",
    "--help",
    "HEAD~1",
    "x^{tree}",
    "a@{1}",
    "@",
    "main..HEAD",
    ":(glob)*",
    ":!README.md",
    "*.txt",
    "dir/-n",
];

fn content(name: &str, round: &str) -> String {
    format!("{name} {round}\n")
}

#[tokio::test]
async fn file_names_are_only_ever_file_names() {
    let r = TestRepo::new();
    r.write("other.txt", "must not match `*.txt`\n");
    for n in NAMES {
        r.write(n, content(n, "committed"));
    }
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "names"]);
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    for n in NAMES {
        r.write(n, content(n, "edited"));
    }
    r.write("other.txt", "edited too\n");
    ws.checkpoint(&s, &t, Side::After).await.unwrap();

    for n in NAMES {
        // A diff limited to the name holds that file and nothing else.
        let d = ws
            .diff(
                &s,
                Point::Before(t.clone()),
                Point::After(t.clone()),
                Some(vec![(*n).to_owned()]),
            )
            .await
            .unwrap_or_else(|e| panic!("diff of `{n}`: {e}"));
        let paths: Vec<_> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec![*n], "diff of `{n}`");
        // Reading at a checkpoint reads that file.
        let read = ws
            .read_at(&s, Point::Before(t.clone()), n, None)
            .await
            .unwrap_or_else(|e| panic!("read of `{n}`: {e}"));
        assert_eq!(read.content, content(n, "committed"), "read of `{n}`");
    }
    // Reverting one name restores only it.
    let out = ws
        .revert(&s, Point::Before(t.clone()), Some(vec!["-x".into()]))
        .await
        .unwrap();
    assert_eq!(out.files, vec!["-x".to_owned()]);
    assert_eq!(r.read("-x"), content("-x", "committed").as_bytes());
    assert_eq!(r.read("--help"), content("--help", "edited").as_bytes());
    // Then all of them.
    ws.revert_to_turn(&s, &t, None).await.unwrap();
    for n in NAMES {
        assert_eq!(r.read(n), content(n, "committed").as_bytes(), "{n}");
    }
    // A name that only looks like `<commit>:<path>` is not found.
    let e = ws
        .read_at(&s, Point::Before(t.clone()), "HEAD:README.md", None)
        .await
        .unwrap_err();
    assert!(matches!(e, WorkspaceError::PathNotFound { .. }), "{e:?}");
    // No option was obeyed: `--output=pwned` would have written `pwned`.
    assert!(!r.exists("pwned"));
    assert!(!r.root.parent().unwrap().join("pwned").exists());
}

#[tokio::test]
async fn a_checkpoint_id_is_never_read_as_a_ref_name() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let cp = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    // Branches named like a short and a full object id.
    r.git(&["branch", "abcdef12"]);
    let field = |e: &WorkspaceError| matches!(e, WorkspaceError::CheckpointNotFound { .. });
    for id in ["abcdef12", "HEAD", "main", "-1", "@", "HEAD~1"] {
        let e = ws
            .diff(&s, Point::Checkpoint(id.to_owned()), Point::Now, None)
            .await
            .unwrap_err();
        assert!(field(&e), "{id}: {e:?}");
    }
    // The full id works.
    ws.diff(&s, Point::Checkpoint(cp.id.clone()), Point::Now, None)
        .await
        .unwrap();
    for bad in ["--all", "refs/heads/main", "HEAD"] {
        assert!(ws.restore_safety(&s, bad).await.is_err(), "{bad}");
    }
}

/// A short id given to `share_checkpoints` names the held checkpoint it
/// abbreviates, even when a branch of that name points at another one.
#[tokio::test]
async fn a_shared_checkpoint_id_is_never_read_as_a_ref_name() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let a = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.write("README.md", "changed\n");
    let b = ws.checkpoint(&s, &t, Side::After).await.unwrap();
    assert_ne!(a.id, b.id);
    let short = &a.id[..12];
    r.git(&["branch", short, &b.id]);
    let fork = session();
    let shared = ws
        .share_checkpoints(&s, &fork, vec![short.to_owned()])
        .await
        .unwrap();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].id, a.id);
    for bad in ["HEAD", "main", "-1", "@", ""] {
        assert!(
            ws.share_checkpoints(&s, &fork, vec![bad.to_owned()])
                .await
                .is_err(),
            "{bad}"
        );
    }
}

fn request(name: &str, branch: Option<&str>, base: Option<&str>) -> WorktreeRequest {
    WorktreeRequest {
        name: name.to_owned(),
        branch: branch.map(str::to_owned),
        base_ref: base.map(str::to_owned),
    }
}

#[tokio::test]
async fn branch_and_base_names_are_plain_names() {
    let r = TestRepo::new();
    r.git(&["checkout", "-q", "-b", "other"]);
    r.git(&["checkout", "-q", "main"]);
    let ws = r.ws().await;
    let data = r.home.join("wt");
    let field = |e: WorkspaceError| e.to_error_object().data.unwrap().field.unwrap();

    for bad in [
        "-b", "--orphan", "-", "@{-1}", "@", "HEAD", "x~1", "x^", "x^{tree}", "a..b", "x:y",
        "a@{0}", "x y", "*",
    ] {
        let e = ws
            .create_worktree(&data, request("w", Some(bad), None))
            .await
            .unwrap_err();
        assert_eq!(field(e), "workspace.branch", "branch `{bad}`");
    }
    for bad in [
        "-x",
        "--orphan=x",
        "--all",
        "HEAD~1",
        "main^",
        "main^{tree}",
        "@{-1}",
        ":/initial",
        "main@{0}",
        "HEAD:README.md",
        "main..HEAD",
        "@",
    ] {
        let e = ws
            .create_worktree(&data, request("w", None, Some(bad)))
            .await
            .unwrap_err();
        assert_eq!(field(e), "workspace.base_ref", "base `{bad}`");
    }
    assert!(
        !r.git(&["branch", "--list"]).contains("agentcode/w"),
        "nothing was created"
    );

    // Plain names and full ids work.
    let head = r.git(&["rev-parse", "HEAD"]).trim().to_owned();
    for (i, base) in ["main", "HEAD", "other", head.as_str()].iter().enumerate() {
        let name = format!("ok{i}");
        let wt = ws
            .create_worktree(
                &data,
                request(&name, Some(&format!("feat/{name}")), Some(base)),
            )
            .await
            .unwrap_or_else(|e| panic!("base `{base}`: {e}"));
        assert!(std::path::Path::new(&wt.path).join("README.md").exists());
        ws.remove_worktree(&data, &wt.path, false).await.unwrap();
    }
}
