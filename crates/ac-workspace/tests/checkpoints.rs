#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_workspace::{CHECKPOINT_REF_ROOT, Point, Side, WorkspaceError};
use common::{TestRepo, is_exec, session, set_exec, symlink, turn};
use pretty_assertions::assert_eq;

/// The files a checkpoint commit holds, with their modes.
fn tree_listing(r: &TestRepo, commit: &str) -> Vec<String> {
    r.git(&[
        "-c",
        "core.quotepath=false",
        "ls-tree",
        "-r",
        "--full-tree",
        commit,
    ])
    .lines()
    .map(|l| {
        let (meta, path) = l.split_once('\t').unwrap();
        format!("{} {path}", meta.split(' ').next().unwrap())
    })
    .collect()
}

fn setup_rich(r: &TestRepo) {
    r.write(".gitignore", "target/\n*.log\n");
    r.write("src/lib.rs", "pub fn a() {}\n");
    r.write("old name.txt", "rename me\nline two\nline three\n");
    r.write("gone.txt", "delete me\n");
    r.write("run.sh", "#!/bin/sh\necho hi\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "base"]);
}

#[tokio::test]
async fn checkpoint_covers_untracked_deleted_renamed_binary_exec_and_symlink() {
    let r = TestRepo::new();
    setup_rich(&r);
    // Working-tree changes, none of them staged.
    r.write("new file.txt", "untracked\n");
    r.write("dossier/résumé.md", "non-ascii\n");
    r.write("target/out.bin", "ignored\n");
    r.write("debug.log", "ignored too\n");
    r.remove("gone.txt");
    std::fs::rename(r.path("old name.txt"), r.path("new name.txt")).unwrap();
    r.write("image.bin", [0u8, 1, 2, 255, 0, 7]);
    set_exec(&r.path("run.sh"), true);
    symlink("src/lib.rs", &r.path("link"));

    let before = r.user_state();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let cp = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    assert_eq!(r.user_state(), before, "the user's state changed");

    assert_eq!(
        cp.git_ref,
        format!("{CHECKPOINT_REF_ROOT}/{}/{}/before", s.as_str(), t.as_str())
    );
    assert_eq!(r.git(&["rev-parse", &cp.git_ref]).trim(), cp.id);
    assert_eq!(
        tree_listing(&r, &cp.id),
        vec![
            "100644 .gitignore",
            "100644 README.md",
            "100644 dossier/résumé.md",
            "100644 image.bin",
            "120000 link",
            "100644 new file.txt",
            "100644 new name.txt",
            "100755 run.sh",
            "100644 src/lib.rs",
        ]
    );
    // The first `before` is also the session's start.
    assert_eq!(
        ws.checkpoint_id(&s, Point::Start).await.unwrap(),
        cp.id,
        "start"
    );
    // The commit has no parent and the ref has no reflog.
    assert_eq!(
        r.git(&["rev-list", "--parents", "-n1", &cp.id]).trim(),
        cp.id
    );
    assert!(!r.root.join(".git/logs/refs/agentcode").exists());
    // Not a branch, tag or stash.
    assert!(!r.git(&["branch", "--all"]).contains("agentcode"));
    assert!(r.git(&["tag"]).is_empty());
    assert!(is_exec(&r.path("run.sh")));
}

#[tokio::test]
async fn staged_changes_and_assume_unchanged_are_captured_and_index_untouched() {
    let r = TestRepo::new();
    setup_rich(&r);
    // Stage one change, leave another unstaged on top of it.
    r.write("src/lib.rs", "staged\n");
    r.git(&["add", "src/lib.rs"]);
    r.write("src/lib.rs", "unstaged on top\n");
    // An assume-unchanged file whose edit must still be captured.
    r.git(&["update-index", "--assume-unchanged", "run.sh"]);
    r.write("run.sh", "#!/bin/sh\necho changed\n");

    let before = r.user_state();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let cp = ws.checkpoint(&s, &t, Side::After).await.unwrap();
    assert_eq!(r.user_state(), before);
    assert_eq!(
        r.git(&["show", &format!("{}:src/lib.rs", cp.id)]),
        "unstaged on top\n"
    );
    assert_eq!(
        r.git(&["show", &format!("{}:run.sh", cp.id)]),
        "#!/bin/sh\necho changed\n"
    );
    // An `after` does not create `start`.
    assert!(matches!(
        ws.checkpoint_id(&s, Point::Start).await,
        Err(WorkspaceError::CheckpointNotFound { .. })
    ));
    // The staged blob is still what the user's index holds.
    assert_eq!(r.git(&["show", ":src/lib.rs"]), "staged\n");
}

#[tokio::test]
async fn checkpoints_work_in_an_unborn_repository_and_a_subdirectory_root() {
    let r = TestRepo::plain();
    r.git(&["init", "-q", "-b", "main"]);
    r.write("a.txt", "a\n");
    r.write("sub/b.txt", "b\n");
    let ws = r.ws().await;
    let s = session();
    let cp = ws.checkpoint(&s, &turn(), Side::Before).await.unwrap();
    assert_eq!(
        tree_listing(&r, &cp.id),
        vec!["100644 a.txt", "100644 sub/b.txt"]
    );
    // The repository still has no commits of its own.
    assert!(
        std::process::Command::new("git")
            .current_dir(&r.root)
            .envs(r.git.env.iter().map(|(k, v)| (k, v)))
            .args(["rev-parse", "--verify", "-q", "HEAD"])
            .status()
            .unwrap()
            .code()
            != Some(0)
    );

    // A root below the top level reports paths relative to itself.
    let sub = r.ws_at(&r.path("sub")).await;
    assert_eq!(sub.repo_info().unwrap().prefix, "sub/");
    let s2 = session();
    let t = turn();
    sub.checkpoint(&s2, &t, Side::Before).await.unwrap();
    r.write("sub/b.txt", "b2\n");
    r.write("a.txt", "outside the root\n");
    sub.checkpoint(&s2, &t, Side::After).await.unwrap();
    let d = sub.diff(&s2, Point::Start, Point::Now, None).await.unwrap();
    let paths: Vec<_> = d.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["b.txt"]);
    let read = sub.read_at(&s2, Point::Start, "b.txt", None).await.unwrap();
    assert_eq!(read.content, "b\n");
}

#[tokio::test]
async fn retaking_replaces_and_delete_removes_every_ref() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let first = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.write("README.md", "changed\n");
    let second = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(
        ws.checkpoint_id(&s, Point::Before(t.clone()))
            .await
            .unwrap(),
        second.id
    );
    // `start` keeps the first.
    assert_eq!(ws.checkpoint_id(&s, Point::Start).await.unwrap(), first.id);
    ws.checkpoint(&s, &t, Side::After).await.unwrap();

    let other = session();
    ws.checkpoint(&other, &turn(), Side::Before).await.unwrap();
    assert_eq!(ws.delete_checkpoints(&s).await.unwrap(), 3);
    assert_eq!(ws.delete_checkpoints(&s).await.unwrap(), 0);
    let left = r.git(&["for-each-ref", "--format=%(refname)", CHECKPOINT_REF_ROOT]);
    assert_eq!(left.lines().count(), 2, "{left}");
    assert!(left.contains(other.as_str()));
}

#[tokio::test]
async fn large_files_are_checkpointed() {
    let r = TestRepo::new();
    let big: Vec<u8> = (0..3 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    r.write("big.bin", &big);
    let ws = r.ws().await;
    let s = session();
    let cp = ws.checkpoint(&s, &turn(), Side::Before).await.unwrap();
    let size = r.git(&["cat-file", "-s", &format!("{}:big.bin", cp.id)]);
    assert_eq!(size.trim(), (3 * 1024 * 1024).to_string());
}

/// `matches_checkpoint` answers whether the working tree is exactly a
/// checkpoint's state, as after a driver rewound files by itself.
#[tokio::test]
async fn matches_checkpoint_compares_the_working_tree() {
    let r = TestRepo::new();
    setup_rich(&r);
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let before = Point::Before(t.clone());
    assert!(ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    assert!(ws.matches_checkpoint(&s, Point::Start).await.unwrap());
    assert!(ws.matches_checkpoint(&s, Point::Now).await.unwrap());

    // An ignored file does not count; an untracked one, an edit, a
    // deletion and a mode change each do.
    r.write("build.log", "ignored\n");
    assert!(ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    r.write("new.txt", "untracked\n");
    assert!(!ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    r.remove("new.txt");
    r.write("src/lib.rs", "pub fn b() {}\n");
    assert!(!ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    r.write("src/lib.rs", "pub fn a() {}\n");
    assert!(ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    r.remove("gone.txt");
    assert!(!ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    r.write("gone.txt", "delete me\n");
    set_exec(&r.path("gone.txt"), true);
    assert!(!ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    set_exec(&r.path("gone.txt"), false);

    // A "rewind" done outside this crate: edit, checkpoint after, put the
    // files back by hand, then verify against the checkpoint before.
    r.write("src/lib.rs", "agent edit\n");
    ws.checkpoint(&s, &t, Side::After).await.unwrap();
    assert!(!ws.matches_checkpoint(&s, before.clone()).await.unwrap());
    assert!(
        ws.matches_checkpoint(&s, Point::After(t.clone()))
            .await
            .unwrap()
    );
    r.write("src/lib.rs", "pub fn a() {}\n");
    assert!(ws.matches_checkpoint(&s, before).await.unwrap());

    let e = ws
        .matches_checkpoint(&s, Point::Before(turn()))
        .await
        .unwrap_err();
    assert!(
        matches!(e, WorkspaceError::CheckpointNotFound { .. }),
        "{e:?}"
    );
}

/// In a sparse checkout, files outside the cone are absent from the disk
/// but a checkpoint still holds them unchanged, so nothing reads as deleted.
#[tokio::test]
async fn sparse_checkouts_keep_files_outside_the_cone() {
    let r = TestRepo::new();
    r.write("inside/a.txt", "a\n");
    r.write("outside/deep/b.txt", "b\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "two dirs"]);
    r.git(&["sparse-checkout", "set", "--cone", "inside"]);
    assert!(!r.exists("outside/deep/b.txt"));
    for sparse_index in ["false", "true"] {
        r.git(&["config", "index.sparse", sparse_index]);
        r.git(&["sparse-checkout", "reapply"]);
        let ws = r.ws().await;
        let (s, t) = (session(), turn());
        let cp = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
        assert!(
            tree_listing(&r, &cp.id)
                .iter()
                .any(|l| l.ends_with(" outside/deep/b.txt")),
            "{sparse_index}"
        );
        r.write("inside/new.txt", "new\n");
        ws.checkpoint(&s, &t, Side::After).await.unwrap();
        let d = ws.diff(&s, Point::Start, Point::Now, None).await.unwrap();
        let paths: Vec<_> = d.files.iter().map(|f| f.path.clone()).collect();
        assert_eq!(paths, ["inside/new.txt"], "{sparse_index}");
        let changes = ws.turn_changes(&s, &t).await.unwrap();
        assert_eq!(changes.files, 1);
        let read = ws
            .read_at(&s, Point::Start, "outside/deep/b.txt", None)
            .await
            .unwrap();
        assert_eq!(read.content, "b\n");
        r.remove("inside/new.txt");
        assert!(ws.matches_checkpoint(&s, Point::Start).await.unwrap());
    }
}

/// An unchanged turn still needs two independent snapshots, but only one
/// index listing per side and no diff process after resolving the trees.
#[tokio::test]
async fn unchanged_turn_lists_once_per_side_and_skips_the_diff() {
    let mut r = TestRepo::new();
    r.git.program = r.home.join("count-git");
    common::script(
        &r.git.program,
        r#"for arg do
            case "$arg" in
                ls-files|rev-parse|diff-tree) echo "$arg" >> "$HOME/calls"; break ;;
            esac
        done
        exec git "$@""#,
    );
    let calls = r.home.join("calls");
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let before = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let after = ws.checkpoint(&s, &t, Side::After).await.unwrap();
    assert_ne!(before.id, after.id);
    let log = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(log.lines().filter(|l| *l == "ls-files").count(), 2);

    std::fs::write(&calls, "").unwrap();
    let changes = ws.turn_changes(&s, &t).await.unwrap();
    assert_eq!((changes.files, changes.added, changes.removed), (0, 0, 0));
    assert_eq!(
        std::fs::read_to_string(&calls).unwrap(),
        "rev-parse\nrev-parse\n"
    );
}

#[tokio::test]
async fn resolving_a_checkpoint_tree_still_requires_a_commit() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let s = session();
    let tree = r.git(&["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    let err = ws
        .changes(&s, Point::Checkpoint(tree.clone()), Point::Now)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::CheckpointNotFound { point } if point == tree));
}
