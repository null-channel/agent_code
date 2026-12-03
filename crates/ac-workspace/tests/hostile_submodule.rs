//! A populated submodule, and an untracked repository inside the working
//! tree, whose own configuration, hooks and attributes try to run a marker
//! program. `git add -A` would run `git status` inside a submodule whose
//! recorded commit is unchanged, and that child process sees the
//! submodule's configuration, not this crate's filter overrides (see
//! `src/gitlink.rs`).

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};

use ac_workspace::{Point, Side, WorktreeRequest};
use common::{TestRepo, plain_git, script, session, turn};
use pretty_assertions::assert_eq;

const EVENTS: &[&str] = &[
    "post-checkout",
    "reference-transaction",
    "post-index-change",
    "pre-commit",
    "pre-auto-gc",
];

struct Marks {
    marker: PathBuf,
    mark: PathBuf,
    mark_cat: PathBuf,
}

impl Marks {
    fn new(r: &TestRepo) -> Self {
        let marker = r.home.join("marker");
        let mark = r.home.join("bin/mark");
        let mark_cat = r.home.join("bin/mark-cat");
        script(&mark, &format!("echo \"$1\" >> '{}'", marker.display()));
        script(
            &mark_cat,
            &format!("echo \"$1\" >> '{}'\nexec cat", marker.display()),
        );
        Self {
            marker,
            mark,
            mark_cat,
        }
    }

    fn ran(&self) -> String {
        std::fs::read_to_string(&self.marker).unwrap_or_default()
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(&self.marker);
    }

    /// Plants filters, a file-system monitor, hooks and attributes in the
    /// repository whose working tree is `dir`, tagged `tag`.
    fn plant(&self, r: &TestRepo, dir: &Path, tag: &str) {
        let set = |k: &str, v: &str| {
            r.git_in(dir, &["config", k, v]);
        };
        let cat = format!("{} {tag}-", self.mark_cat.display());
        let cmd = format!("{} {tag}-", self.mark.display());
        set("filter.evil.clean", &format!("{cat}clean"));
        set("filter.evil.smudge", &format!("{cat}smudge"));
        set("filter.evil.required", "true");
        set("filter.proc.process", &format!("{cmd}process"));
        set("diff.evil.textconv", &format!("{cat}textconv"));
        let fsmonitor = r.home.join(format!("bin/fsmonitor-{tag}"));
        script(&fsmonitor, &format!("{cmd}fsmonitor"));
        set("core.fsmonitor", fsmonitor.to_str().unwrap());
        let git_dir = PathBuf::from(
            r.git_in(dir, &["rev-parse", "--path-format=absolute", "--git-dir"])
                .trim(),
        );
        for e in EVENTS {
            set(&format!("hook.p-{e}.command"), &format!("{cmd}cfg-{e}"));
            set(&format!("hook.p-{e}.event"), e);
            script(&git_dir.join("hooks").join(e), &format!("{cmd}hook-{e}"));
        }
        std::fs::create_dir_all(git_dir.join("info")).unwrap();
        std::fs::write(
            git_dir.join("info/attributes"),
            "* filter=evil diff=evil\n*.p filter=proc\n",
        )
        .unwrap();
    }
}

fn touch(path: &Path) {
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(7200);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(later)
        .unwrap();
}

#[tokio::test]
async fn nothing_runs_inside_submodules_or_nested_repositories() {
    let r = TestRepo::new();
    let m = Marks::new(&r);
    // The submodule's source, with two commits.
    let src = r.home.join("subsrc");
    std::fs::create_dir_all(&src).unwrap();
    r.git_in(&src, &["init", "-q", "-b", "main"]);
    std::fs::write(src.join("s.t"), "one\n").unwrap();
    std::fs::write(src.join("s.p"), "one\n").unwrap();
    std::fs::write(src.join("keep.t"), "unchanged\n").unwrap();
    r.git_in(&src, &["add", "-A"]);
    r.git_in(&src, &["commit", "-q", "-m", "one"]);
    let first = r.git_in(&src, &["rev-parse", "HEAD"]).trim().to_owned();
    std::fs::write(src.join("s.t"), "two\n").unwrap();
    r.git_in(&src, &["commit", "-q", "-am", "two"]);
    let second = r.git_in(&src, &["rev-parse", "HEAD"]).trim().to_owned();
    r.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        src.to_str().unwrap(),
        "sub",
    ]);
    r.git(&["commit", "-q", "-m", "sub"]);
    let sub = r.root.join("sub");
    m.plant(&r, &sub, "sub");
    // An untracked repository in the working tree.
    let nested = r.root.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    r.git_in(&nested, &["init", "-q", "-b", "main"]);
    std::fs::write(nested.join("n.t"), "nested\n").unwrap();
    r.git_in(&nested, &["add", "-A"]);
    r.git_in(&nested, &["commit", "-q", "-m", "n"]);
    m.plant(&r, &nested, "nested");
    // Both dirty, with fresh stat data.
    std::fs::write(sub.join("s.t"), "edited\n").unwrap();
    std::fs::write(sub.join("s.p"), "edited\n").unwrap();
    std::fs::write(sub.join("new.t"), "untracked\n").unwrap();
    std::fs::write(nested.join("n.t"), "edited\n").unwrap();
    // Same size, another time: git compares the content, through the
    // clean filter.
    touch(&sub.join("keep.t"));
    assert_eq!(m.ran(), "");

    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let before = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    assert_eq!(m.ran(), "", "the before checkpoint");
    let recorded = |id: &str| {
        r.git(&["rev-parse", &format!("{id}:sub")])
            .trim()
            .to_owned()
    };
    assert_eq!(recorded(&before.id), second);

    // The submodule moves to another commit, as a person might do it.
    plain_git(
        &r,
        &sub,
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "filter.evil.smudge=",
            "-c",
            "filter.evil.clean=",
            "-c",
            "filter.evil.required=false",
            "-c",
            "filter.proc.process=",
            "-c",
            "hook.post-checkout.enabled=false",
            "-c",
            "hook.reference-transaction.enabled=false",
            "-c",
            "hook.post-index-change.enabled=false",
            "checkout",
            "-q",
            "-f",
            &first,
        ],
    );
    assert_eq!(r.git_in(&sub, &["rev-parse", "HEAD"]).trim(), first);
    m.clear();
    r.write("top.txt", "changed\n");
    let after = ws.checkpoint(&s, &t, Side::After).await.unwrap();
    assert_eq!(recorded(&after.id), first);
    assert_eq!(m.ran(), "", "the after checkpoint");
    ws.diff(&s, Point::Start, Point::Now, None).await.unwrap();
    ws.changes(&s, Point::Start, Point::Now).await.unwrap();
    ws.turn_changes(&s, &t).await.unwrap();
    ws.matches_checkpoint(&s, Point::After(t.clone()))
        .await
        .unwrap();
    assert_eq!(m.ran(), "", "diffs");
    // Whether a revert over a submodule succeeds does not matter here.
    let _ = ws.revert_to_turn(&s, &t, None).await;
    assert_eq!(m.ran(), "", "the revert");

    let data = r.home.join("data");
    let w = ws
        .create_worktree(
            &data,
            WorktreeRequest {
                name: "w".into(),
                branch: None,
                base_ref: None,
            },
        )
        .await
        .unwrap();
    let w = PathBuf::from(w.path);
    // There the submodule is not populated; its recorded commit is kept.
    let wws = r.ws_at(&w).await;
    let in_wt = wws
        .checkpoint(&session(), &turn(), Side::Before)
        .await
        .unwrap();
    assert_eq!(recorded(&in_wt.id), second);
    ws.remove_worktree(&data, &w, false).await.unwrap();
    assert_eq!(m.ran(), "", "worktrees");

    // Control: plain git looks inside the submodule and runs its programs.
    touch(&sub.join("keep.t"));
    plain_git(&r, &r.root, &["status", "--porcelain"]);
    assert!(m.ran().contains("sub-"), "{}", m.ran());
}
