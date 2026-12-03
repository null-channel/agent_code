#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::methods::{DiffPoint, FileChange, FileDiff, WorkspaceDiffParams};
use ac_protocol::model::Changes;
use ac_workspace::{Point, Side, Workspace};
use common::{TestRepo, session, set_exec, symlink, turn};
use pretty_assertions::assert_eq;

fn summary(files: &[FileDiff]) -> Vec<String> {
    files
        .iter()
        .map(|f| {
            format!(
                "{} {}{} +{} -{}{}",
                f.change,
                f.old_path
                    .as_ref()
                    .map(|o| format!("{o} -> "))
                    .unwrap_or_default(),
                f.path,
                f.added,
                f.removed,
                if f.binary { " binary" } else { "" }
            )
        })
        .collect()
}

async fn diff(ws: &Workspace, s: &ac_protocol::SessionId, a: Point, b: Point) -> Vec<String> {
    summary(&ws.diff(s, a, b, None).await.unwrap().files)
}

#[tokio::test]
async fn diffs_between_every_pair_of_points() {
    let r = TestRepo::new();
    r.write("keep.txt", "one\ntwo\nthree\n");
    r.write("old name.txt", "a\nb\nc\nd\ne\nf\n");
    r.write("run.sh", "echo\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "base"]);
    let ws = r.ws().await;
    let s = session();

    // Turn 1: modify, add (with a space and non-ASCII), delete.
    let t1 = turn();
    ws.checkpoint(&s, &t1, Side::Before).await.unwrap();
    r.write("keep.txt", "one\n2\nthree\nfour\n");
    r.write("dossier/résumé v2.md", "x\n");
    r.remove("README.md");
    ws.checkpoint(&s, &t1, Side::After).await.unwrap();

    // Turn 2: rename with an edit, binary file, exec bit, symlink.
    let t2 = turn();
    ws.checkpoint(&s, &t2, Side::Before).await.unwrap();
    std::fs::rename(r.path("old name.txt"), r.path("new name.txt")).unwrap();
    r.write("new name.txt", "a\nb\nc\nd\ne\nF\n");
    r.write("blob.bin", [0u8, 159, 146, 150, 0]);
    set_exec(&r.path("run.sh"), true);
    symlink("keep.txt", &r.path("link"));
    ws.checkpoint(&s, &t2, Side::After).await.unwrap();

    // After the last checkpoint: one more edit, only visible at `now`.
    r.write("keep.txt", "one\n2\nthree\nfour\nfive\n");

    let turn1 = vec![
        "added dossier/résumé v2.md +1 -0",
        "modified keep.txt +2 -1",
        "deleted README.md +0 -1",
    ];
    let mut sorted1 = turn1.clone();
    sorted1.sort_by_key(|l| l.split(' ').nth(1).unwrap().to_owned());
    let got1 = diff(&ws, &s, Point::Before(t1.clone()), Point::After(t1.clone())).await;
    assert_eq!(got1, sorted1);
    // `start` is turn 1's before.
    assert_eq!(
        diff(&ws, &s, Point::Start, Point::After(t1.clone())).await,
        sorted1
    );

    let turn2 = diff(&ws, &s, Point::Before(t2.clone()), Point::After(t2.clone())).await;
    assert_eq!(
        turn2,
        vec![
            "added blob.bin +0 -0 binary",
            "added link +1 -0",
            "renamed old name.txt -> new name.txt +1 -1",
            "modified run.sh +0 -0",
        ]
    );
    // Between the turns nothing happened.
    assert!(
        diff(&ws, &s, Point::After(t1.clone()), Point::Before(t2.clone()))
            .await
            .is_empty()
    );
    // After turn 2 to now: the last edit only.
    assert_eq!(
        diff(&ws, &s, Point::After(t2.clone()), Point::Now).await,
        vec!["modified keep.txt +1 -0"]
    );
    // Start to now: everything; a point to itself: nothing.
    let all = diff(&ws, &s, Point::Start, Point::Now).await;
    assert_eq!(all.len(), 7, "{all:#?}");
    assert!(diff(&ws, &s, Point::Now, Point::Now).await.is_empty());
    assert!(diff(&ws, &s, Point::Start, Point::Start).await.is_empty());
    // Backwards is the inverse.
    let back = diff(&ws, &s, Point::After(t1.clone()), Point::Before(t1.clone())).await;
    assert!(
        back.contains(&"added README.md +1 -0".to_owned()),
        "{back:?}"
    );

    // The protocol params apply the turn semantics: `from` a turn is before
    // it, `to` a turn is after it; absent is start / now.
    let p = WorkspaceDiffParams {
        session_id: s.clone(),
        from: Some(DiffPoint::Turn(t2.clone())),
        to: Some(DiffPoint::Turn(t2.clone())),
        paths: None,
    };
    assert_eq!(summary(&ws.diff_params(&p).await.unwrap().files), turn2);
    let p = WorkspaceDiffParams {
        session_id: s.clone(),
        from: None,
        to: None,
        paths: None,
    };
    assert_eq!(summary(&ws.diff_params(&p).await.unwrap().files), all);

    // Changes for the turn (metrics.md 1.1).
    assert_eq!(
        ws.turn_changes(&s, &t1).await.unwrap(),
        Changes {
            files: 3,
            added: 3,
            removed: 2
        }
    );
    assert_eq!(
        ws.turn_changes(&s, &t2).await.unwrap(),
        Changes {
            files: 4,
            added: 2,
            removed: 1
        }
    );
}

#[tokio::test]
async fn unified_diffs_paths_filter_and_quoting() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.write("README.md", "hello\nworld\n");
    r.write("dir with space/ünï.txt", "diff --git a/x b/x\n");
    r.write("other/x.txt", "x\n");

    let files = ws
        .diff(&s, Point::Start, Point::Now, None)
        .await
        .unwrap()
        .files;
    assert_eq!(files.len(), 3);
    let readme = files.iter().find(|f| f.path == "README.md").unwrap();
    assert_eq!(
        readme.unified,
        "diff --git a/README.md b/README.md\n\
         index ce01362..94954ab 100644\n\
         --- a/README.md\n\
         +++ b/README.md\n\
         @@ -1 +1,2 @@\n hello\n+world\n"
    );
    // Content that looks like a header does not split the patch.
    let weird = files
        .iter()
        .find(|f| f.path == "dir with space/ünï.txt")
        .unwrap();
    assert!(
        weird.unified.contains("+diff --git a/x b/x"),
        "{}",
        weird.unified
    );
    assert_eq!((weird.added, weird.change.clone()), (1, FileChange::Added));

    // Filters: a file, a directory, a literal path with glob characters.
    let only = |paths: &[&str]| {
        let ws = ws.clone();
        let s = s.clone();
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        async move {
            let d = ws
                .diff(&s, Point::Start, Point::Now, Some(paths))
                .await
                .unwrap();
            d.files.into_iter().map(|f| f.path).collect::<Vec<_>>()
        }
    };
    assert_eq!(only(&["README.md"]).await, vec!["README.md"]);
    assert_eq!(
        only(&["dir with space"]).await,
        vec!["dir with space/ünï.txt"]
    );
    assert_eq!(only(&["./other/../other/"]).await, vec!["other/x.txt"]);
    assert!(only(&["*.md"]).await.is_empty(), "pathspecs are literal");
    let err = ws
        .diff(&s, Point::Start, Point::Now, Some(vec!["../x".into()]))
        .await
        .unwrap_err();
    let obj = err.to_error_object();
    assert_eq!(obj.code, ac_protocol::ErrorCode::INVALID_PARAMS);
    assert_eq!(obj.data.unwrap().field.as_deref(), Some("paths"));
}

#[tokio::test]
async fn missing_points_are_not_found() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    let err = ws
        .diff(&s, Point::Start, Point::Now, None)
        .await
        .unwrap_err();
    let obj = err.to_error_object();
    assert_eq!(obj.code, ac_protocol::ErrorCode::NOT_FOUND);
    assert_eq!(obj.data.unwrap().id.as_deref(), Some("start"));
    let err = ws
        .diff(&s, Point::Before(t.clone()), Point::Now, None)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_error_object().data.unwrap().id.as_deref(),
        Some(t.as_str())
    );
    let err = ws
        .changes(&s, Point::Checkpoint("not-hex".into()), Point::Now)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_error_object().code,
        ac_protocol::ErrorCode::NOT_FOUND
    );
    // A stored checkpoint id works as a point.
    let cp = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.write("README.md", "x\n");
    let c = ws
        .changes(&s, Point::Checkpoint(cp.id), Point::Now)
        .await
        .unwrap();
    assert_eq!(
        c,
        Changes {
            files: 1,
            added: 1,
            removed: 1
        }
    );
}

/// A path that changes type (file, symbolic link, submodule) gets one
/// entry whose patch holds both halves git prints for it, and the other
/// entries keep their own patches.
#[tokio::test]
async fn type_changes_pair_with_their_patches() {
    let r = TestRepo::new();
    r.write("a file", "one\n");
    r.write("b link", "unused\n");
    r.write("c sub", "file\n");
    r.write("d plain.txt", "plain\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "x"]);
    std::fs::remove_file(r.path("b link")).unwrap();
    symlink("README.md", &r.path("b link"));
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "y"]);
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();

    std::fs::remove_file(r.path("a file")).unwrap();
    symlink("README.md", &r.path("a file"));
    std::fs::remove_file(r.path("b link")).unwrap();
    r.write("b link", "now a file\n");
    std::fs::remove_file(r.path("c sub")).unwrap();
    std::fs::create_dir(r.path("c sub")).unwrap();
    r.write("c sub/x", "x\n");
    r.git_in(&r.path("c sub"), &["init", "-q"]);
    r.git_in(&r.path("c sub"), &["add", "x"]);
    r.git_in(&r.path("c sub"), &["commit", "-q", "-m", "x"]);
    r.write("d plain.txt", "changed\n");

    let files = ws
        .diff(&s, Point::Start, Point::Now, None)
        .await
        .unwrap()
        .files;
    assert_eq!(
        summary(&files),
        vec![
            "modified a file +1 -1",
            "modified b link +1 -1",
            "modified c sub +1 -1",
            "modified d plain.txt +1 -1",
        ]
    );
    for f in &files[..3] {
        assert_eq!(f.unified.matches("diff --git ").count(), 2, "{}", f.path);
        assert!(f.unified.contains("deleted file mode"), "{}", f.path);
        assert!(f.unified.contains("new file mode"), "{}", f.path);
    }
    assert!(files[0].unified.contains("-one\n") && files[0].unified.contains("+README.md"));
    assert!(files[1].unified.contains("+now a file"));
    assert!(files[2].unified.contains("+Subproject commit"));
    assert_eq!(files[3].unified.matches("diff --git ").count(), 1);
    assert!(files[3].unified.contains("-plain\n+changed\n"));
    assert_eq!(
        ws.changes(&s, Point::Start, Point::Now)
            .await
            .unwrap()
            .files,
        4
    );
}
