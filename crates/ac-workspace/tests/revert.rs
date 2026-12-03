#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ErrorCode;
use ac_workspace::{Point, RevertBlock, Side, WorkspaceError};
use common::{TestRepo, is_exec, list_tree, session, set_exec, symlink, turn};
use pretty_assertions::assert_eq;

/// Every non-`.git` file with its content (symlinks as `-> target`).
fn snapshot(r: &TestRepo) -> Vec<(String, String)> {
    list_tree(&r.root)
        .into_iter()
        .filter(|p| !p.starts_with(".git/"))
        .map(|p| {
            let full = r.path(&p);
            let m = full.symlink_metadata().unwrap();
            let v = if m.file_type().is_symlink() {
                format!("-> {}", std::fs::read_link(&full).unwrap().display())
            } else {
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&std::fs::read(&full).unwrap()),
                    if is_exec(&full) { " [x]" } else { "" }
                )
            };
            (p, v)
        })
        .collect()
}

fn setup(r: &TestRepo) {
    r.write(".gitignore", "*.log\n");
    r.write("src/lib.rs", "fn a() {}\n");
    r.write("old name.txt", "rename me\n");
    r.write("run.sh", "echo\n");
    r.write("dir/nested/file.txt", "deep\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "base"]);
    r.write("untracked at start.txt", "u\n");
    r.write("keep.log", "ignored, survives\n");
}

#[tokio::test]
async fn revert_round_trip_and_undo_through_the_safety_snapshot() {
    let r = TestRepo::new();
    setup(&r);
    let ws = r.ws().await;
    let s = session();
    let t1 = turn();
    let start = snapshot(&r);
    let index_before = std::fs::read(r.root.join(".git/index")).unwrap();
    let head_before = r.git(&["rev-parse", "HEAD"]);

    ws.checkpoint(&s, &t1, Side::Before).await.unwrap();
    r.write("src/lib.rs", "fn a() { changed }\n");
    r.write("brand new/fïle.txt", "new\n");
    r.remove("untracked at start.txt");
    std::fs::rename(r.path("old name.txt"), r.path("new name.txt")).unwrap();
    set_exec(&r.path("run.sh"), true);
    symlink("src/lib.rs", &r.path("a link"));
    // A file replaced by a directory and a directory replaced by a file.
    std::fs::remove_dir_all(r.path("dir")).unwrap();
    r.write("dir", "now a file\n");
    ws.checkpoint(&s, &t1, Side::After).await.unwrap();
    let t2 = turn();
    ws.checkpoint(&s, &t2, Side::Before).await.unwrap();
    r.write("src/lib.rs", "turn two\n");
    ws.checkpoint(&s, &t2, Side::After).await.unwrap();
    let after = snapshot(&r);

    let out = ws.revert_to_turn(&s, &t1, None).await.unwrap();
    assert_eq!(snapshot(&r), start, "the working tree is back at the start");
    assert_eq!(
        out.files,
        vec![
            "a link",
            "brand new/fïle.txt",
            "dir",
            "dir/nested/file.txt",
            "new name.txt",
            "old name.txt",
            "run.sh",
            "src/lib.rs",
            "untracked at start.txt",
        ]
    );
    assert!(!r.exists("brand new"), "emptied directories are removed");
    assert_eq!(
        std::fs::read(r.root.join(".git/index")).unwrap(),
        index_before
    );
    assert_eq!(r.git(&["rev-parse", "HEAD"]), head_before);
    assert!(
        ws.diff(&s, Point::Before(t1.clone()), Point::Now, None)
            .await
            .unwrap()
            .files
            .is_empty()
    );

    // Undo the revert from its safety snapshot.
    let safety = out.safety.unwrap();
    assert!(safety.git_ref.contains("/safety/"));
    ws.revert(&s, Point::Checkpoint(safety.id), None)
        .await
        .unwrap();
    assert_eq!(snapshot(&r), after);

    // Reverting to where we already are changes nothing.
    let again = ws.revert(&s, Point::After(t2), None).await.unwrap();
    assert!(again.files.is_empty() && again.safety.is_none());
}

#[tokio::test]
async fn revert_only_some_paths() {
    let r = TestRepo::new();
    setup(&r);
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.write("src/lib.rs", "changed\n");
    r.write("run.sh", "changed\n");
    r.write("src/extra.rs", "added\n");
    let out = ws
        .revert_to_turn(&s, &t, Some(vec!["src".into()]))
        .await
        .unwrap();
    assert_eq!(out.files, vec!["src/extra.rs", "src/lib.rs"]);
    assert_eq!(r.read("src/lib.rs"), b"fn a() {}\n");
    assert_eq!(r.read("run.sh"), b"changed\n");
    assert!(!r.exists("src/extra.rs"));
}

#[tokio::test]
async fn revert_refuses_to_overwrite_ignored_files() {
    let r = TestRepo::new();
    setup(&r);
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    r.write("gen.txt", "was untracked\n");
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    // Now gen.txt is ignored and has new content no checkpoint holds.
    r.write(".gitignore", "*.log\ngen.txt\n");
    r.write("gen.txt", "precious and ignored\n");
    let err = ws.revert_to_turn(&s, &t, None).await.unwrap_err();
    assert!(
        matches!(
            &err,
            WorkspaceError::RevertBlocked(RevertBlock::IgnoredInTheWay { path, .. }) if path == "gen.txt"
        ),
        "{err:?}"
    );
    let obj = err.to_error_object();
    assert_eq!(obj.code, ErrorCode::CONFLICT);
    assert!(obj.message.contains("gen.txt"), "{}", obj.message);
    // Nothing was changed.
    assert_eq!(r.read("gen.txt"), b"precious and ignored\n");
    assert_eq!(r.read(".gitignore"), b"*.log\ngen.txt\n");

    // An ignored file inside a directory where a file must come back.
    let r = TestRepo::new();
    r.write("cache", "a file\n");
    let ws = r.ws().await;
    let s = session();
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.remove("cache");
    r.write(".gitignore", "*.tmp\n");
    r.write("cache/data.tmp", "ignored\n");
    let err = ws.revert_to_turn(&s, &t, None).await.unwrap_err();
    assert!(
        matches!(
            err,
            WorkspaceError::RevertBlocked(RevertBlock::IgnoredInTheWay { .. })
        ),
        "{err:?}"
    );
    assert!(r.exists("cache/data.tmp"));
}

#[tokio::test]
async fn revert_refuses_during_a_merge_with_conflicts() {
    let r = TestRepo::new();
    r.write("f.txt", "base\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "base"]);
    r.git(&["checkout", "-q", "-b", "other"]);
    r.write("f.txt", "other\n");
    r.git(&["commit", "-q", "-am", "other"]);
    r.git(&["checkout", "-q", "main"]);
    r.write("f.txt", "main\n");
    r.git(&["commit", "-q", "-am", "main"]);
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    // A conflicted merge.
    let status = std::process::Command::new("git")
        .current_dir(&r.root)
        .envs(r.git.env.iter().map(|(k, v)| (k, v)))
        .args(["merge", "-q", "other"])
        .output()
        .unwrap();
    assert!(!status.status.success());
    let err = ws.revert_to_turn(&s, &t, None).await.unwrap_err();
    assert!(
        matches!(
            err,
            WorkspaceError::RevertBlocked(RevertBlock::OperationInProgress(_))
        ),
        "{err:?}"
    );
    // Conflicts left after the merge state is gone are refused too.
    std::fs::remove_file(r.root.join(".git/MERGE_HEAD")).unwrap();
    let err = ws.revert_to_turn(&s, &t, None).await.unwrap_err();
    assert!(
        matches!(&err, WorkspaceError::RevertBlocked(RevertBlock::UnmergedPaths(p)) if p == "f.txt"),
        "{err:?}"
    );
}

#[tokio::test]
async fn revert_refuses_nested_repositories() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    std::fs::create_dir_all(r.path("vendor/lib")).unwrap();
    r.git_in(&r.path("vendor/lib"), &["init", "-q", "-b", "main"]);
    r.write("vendor/lib/x.txt", "x\n");
    r.git_in(&r.path("vendor/lib"), &["add", "-A"]);
    r.git_in(&r.path("vendor/lib"), &["commit", "-q", "-m", "x"]);
    let err = ws.revert_to_turn(&s, &t, None).await.unwrap_err();
    assert!(
        matches!(&err, WorkspaceError::RevertBlocked(RevertBlock::Submodule(p)) if p == "vendor/lib"),
        "{err:?}"
    );
    assert!(r.exists("vendor/lib/x.txt"));
}

/// A root below the top level reverts only what is under it, with names
/// that need care on the command line and in pathspecs.
#[tokio::test]
async fn revert_in_a_subdirectory_root_and_of_type_changes() {
    let r = TestRepo::new();
    r.write("sub/a.txt", "a\n");
    r.write("sub/f", "one\n");
    r.write("other/b.txt", "b\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "x"]);
    symlink("a.txt", &r.path("sub/l"));
    let ws = r.ws_at(&r.path("sub")).await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let index = std::fs::read(r.root.join(".git/index")).unwrap();

    r.write("sub/a.txt", "changed\n");
    r.write("sub/new\nline.txt", "n\n");
    r.write("sub/-dash", "n\n");
    r.write("sub/*.txt", "glob\n");
    std::fs::remove_file(r.path("sub/f")).unwrap();
    symlink("a.txt", &r.path("sub/f"));
    std::fs::remove_file(r.path("sub/l")).unwrap();
    r.write("sub/l", "now a file\n");
    r.write("other/b.txt", "changed\n");

    let out = ws.revert_to_turn(&s, &t, None).await.unwrap();
    assert_eq!(
        out.files,
        vec!["*.txt", "-dash", "a.txt", "f", "l", "new\nline.txt"]
    );
    assert_eq!(r.read("sub/a.txt"), b"a\n");
    assert_eq!(r.read("sub/f"), b"one\n");
    assert!(
        r.path("sub/l")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );
    for gone in ["sub/new\nline.txt", "sub/-dash", "sub/*.txt"] {
        assert!(!r.exists(gone), "{gone}");
    }
    assert_eq!(r.read("other/b.txt"), b"changed\n", "outside the root");
    assert_eq!(
        std::fs::read(r.root.join(".git/index")).unwrap(),
        index,
        "the user's index changed"
    );
}
