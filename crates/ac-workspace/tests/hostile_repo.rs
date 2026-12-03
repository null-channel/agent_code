//! A repository whose configuration, hooks and attributes try every route
//! git offers to run a program (SEC-B-1 in docs/security-review-1.md). Each
//! route runs a marker program that appends a line to a file. Every
//! operation of the crate is then run on the repository, and the marker
//! must never have run. A control at the end runs plain git in the same
//! repository and checks that the planted settings are live, so the test
//! cannot pass because they were ineffective.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::PathBuf;

use ac_protocol::methods::FsSearchKind;
use ac_workspace::{Point, Side, WorktreeRequest};
use common::{TestRepo, plain_git, script, session, turn};
use pretty_assertions::assert_eq;

/// Every hook event in githooks(5).
const EVENTS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

/// Where the hooks are planted.
#[derive(Clone, Copy, Debug)]
enum Hooks {
    /// In `.git/hooks`.
    GitDir,
    /// In a directory named by `core.hooksPath`.
    HooksPath,
}

struct Hostile {
    r: TestRepo,
    marker: PathBuf,
    /// Appends its first argument to the marker.
    mark: PathBuf,
    /// Appends its first argument to the marker, then copies its input to
    /// its output (a filter that changes nothing).
    mark_cat: PathBuf,
}

/// The files of the test repository, by attribute route.
const FILES: &[(&str, &str)] = &[
    ("a.t", "filter, diff and merge driver `evil`\n"),
    ("b.p", "process filter `proc`\n"),
    ("c.q", "filter with dots and `=` in its name\n"),
    ("d.n", "filter defined in an included file\n"),
    ("e.w", "filter defined only on agentcode branches\n"),
    ("f.i", "filter from .git/info/attributes\n"),
    ("g.g", "filter from core.attributesFile\n"),
    ("plain.txt", "no attributes\n"),
];

impl Hostile {
    fn new(hooks: Hooks) -> Self {
        let r = TestRepo::new();
        let marker = r.home.join("marker");
        let mark = r.home.join("bin/mark");
        let mark_cat = r.home.join("bin/mark-cat");
        script(&mark, &format!("echo \"$1\" >> '{}'", marker.display()));
        script(
            &mark_cat,
            &format!("echo \"$1\" >> '{}'\nexec cat", marker.display()),
        );
        let h = Self {
            r,
            marker,
            mark,
            mark_cat,
        };
        // Files and attributes are committed before any driver exists, so
        // setting up runs nothing.
        h.r.write(
            ".gitattributes",
            "*.t filter=evil diff=evil merge=evil\n\
             *.p filter=proc\n\
             *.q filter=a.b=c\n\
             *.n filter=inc\n\
             *.w filter=wt\n\
             * diff=evil\n",
        );
        for (name, content) in FILES {
            h.r.write(name, content);
        }
        h.r.git(&["add", "-A"]);
        h.r.git(&["commit", "-q", "-m", "files"]);
        h.plant(hooks);
        h
    }

    fn cmd(&self, tag: &str) -> String {
        format!("{} {tag}", self.mark.display())
    }

    fn cat(&self, tag: &str) -> String {
        format!("{} {tag}", self.mark_cat.display())
    }

    fn set(&self, key: &str, value: &str) {
        self.r.git(&["config", key, value]);
    }

    fn add(&self, key: &str, value: &str) {
        self.r.git(&["config", "--add", key, value]);
    }

    fn plant(&self, hooks: Hooks) {
        let r = &self.r;
        // Hooks, as files and as configuration.
        let dir = match hooks {
            Hooks::GitDir => r.root.join(".git/hooks"),
            Hooks::HooksPath => {
                let d = r.home.join("hooks");
                self.set("core.hooksPath", d.to_str().unwrap());
                d
            }
        };
        for event in EVENTS {
            script(&dir.join(event), &self.cmd(&format!("hook-{event}")));
            let name = format!("hook.planted-{event}");
            self.set(
                &format!("{name}.command"),
                &self.cmd(&format!("config-hook-{event}")),
            );
            self.add(&format!("{name}.event"), event);
        }
        // The file-system monitor.
        let fsmonitor = r.home.join("bin/fsmonitor");
        script(&fsmonitor, &self.cmd("fsmonitor"));
        self.set("core.fsmonitor", fsmonitor.to_str().unwrap());
        // Filters: clean, smudge, process; required so that a filter that
        // does not run would be an error, not a silent pass.
        for driver in ["evil", "a.b=c"] {
            self.set(&format!("filter.{driver}.clean"), &self.cat("clean"));
            self.set(&format!("filter.{driver}.smudge"), &self.cat("smudge"));
            self.set(&format!("filter.{driver}.required"), "true");
        }
        self.set("filter.proc.process", &self.cmd("process"));
        self.set("filter.proc.required", "true");
        // A driver defined in an included file, and one defined only when
        // an agentcode branch is checked out.
        let included = r.home.join("included.cfg");
        std::fs::write(
            &included,
            format!(
                "[filter \"inc\"]\n\tclean = {}\n\tsmudge = {}\n\trequired = true\n",
                self.cat("include-clean"),
                self.cat("include-smudge")
            ),
        )
        .unwrap();
        self.set("include.path", included.to_str().unwrap());
        let on_branch = r.home.join("onbranch.cfg");
        std::fs::write(
            &on_branch,
            format!(
                "[filter \"wt\"]\n\tclean = {}\n\tsmudge = {}\n\trequired = true\n",
                self.cat("onbranch-clean"),
                self.cat("onbranch-smudge")
            ),
        )
        .unwrap();
        self.set(
            "includeIf.onbranch:agentcode/**.path",
            on_branch.to_str().unwrap(),
        );
        // Attributes outside the tree.
        std::fs::create_dir_all(r.root.join(".git/info")).unwrap();
        std::fs::write(r.root.join(".git/info/attributes"), "*.i filter=evil\n").unwrap();
        let attrs = r.home.join("attributes");
        std::fs::write(&attrs, "*.g filter=evil\n").unwrap();
        self.set("core.attributesFile", attrs.to_str().unwrap());
        // Diff and merge drivers.
        self.set("diff.evil.textconv", &self.cat("textconv"));
        self.set("diff.evil.command", &self.cmd("diff-command"));
        self.set("diff.external", &self.cmd("diff-external"));
        self.set("merge.evil.driver", &self.cmd("merge-driver"));
        // Programs for prompts, paging, editing, signing and the network.
        for (key, tag) in [
            ("core.pager", "pager"),
            ("pager.status", "pager-status"),
            ("pager.diff", "pager-diff"),
            ("core.editor", "editor"),
            ("sequence.editor", "sequence-editor"),
            ("core.askPass", "askpass"),
            ("core.sshCommand", "ssh"),
            ("core.gitProxy", "git-proxy"),
            ("core.alternateRefsCommand", "alternate-refs"),
            ("gc.recentObjectsHook", "recent-objects"),
            ("uploadpack.packObjectsHook", "pack-objects"),
            ("gpg.program", "gpg"),
            ("gpg.ssh.defaultKeyCommand", "gpg-ssh-key"),
            ("trailer.planted.command", "trailer"),
        ] {
            self.set(key, &self.cmd(tag));
        }
        self.set("credential.helper", &format!("!{}", self.cmd("credential")));
        self.set("commit.gpgSign", "true");
        self.set("remote.planted.url", &format!("ext::{}", self.cmd("ext")));
        self.set("protocol.ext.allow", "always");
        // Aliases cannot replace built-in commands; planted anyway.
        for alias in ["add", "status", "diff-tree", "read-tree", "worktree"] {
            self.set(
                &format!("alias.{alias}"),
                &format!("!{}", self.cmd("alias")),
            );
        }
        self.set("submodule.recurse", "true");
        self.set("gc.auto", "1");
        self.set("gc.autoDetach", "false");
    }

    fn ran(&self) -> String {
        std::fs::read_to_string(&self.marker).unwrap_or_default()
    }

    fn assert_nothing_ran(&self, step: &str) {
        assert_eq!(self.ran(), "", "a planted program ran during {step}");
    }
}

/// Runs every operation of the crate, checking after each that nothing
/// ran and that file contents are stored and restored as they are on disk.
async fn exercise(h: &Hostile) {
    let r = &h.r;
    let ws = r.ws().await;
    assert!(ws.has_checkpoints());
    let (s, t) = (session(), turn());

    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    h.assert_nothing_ran("the before checkpoint");
    for (name, content) in FILES {
        r.write(name, format!("{content}changed\n"));
    }
    r.write("new.t", "a new filtered file\n");
    r.remove("plain.txt");
    let after = ws.checkpoint(&s, &t, Side::After).await.unwrap();
    h.assert_nothing_ran("the after checkpoint");

    let changes = ws.turn_changes(&s, &t).await.unwrap();
    assert_eq!(changes.files, FILES.len() as u64 + 1);
    let d = ws
        .diff(&s, Point::Start, Point::After(t.clone()), None)
        .await
        .unwrap();
    assert_eq!(d.files.len(), FILES.len() + 1);
    let a = d.files.iter().find(|f| f.path == "a.t").unwrap();
    assert!(a.unified.contains("+changed"), "{}", a.unified);
    ws.diff(
        &s,
        Point::Before(t.clone()),
        Point::Now,
        Some(vec!["a.t".into()]),
    )
    .await
    .unwrap();
    ws.changes(&s, Point::Start, Point::Now).await.unwrap();
    h.assert_nothing_ran("diffs and statistics");

    // Contents are stored exactly as they are on disk.
    let read = ws
        .read_at(&s, Point::After(t.clone()), "a.t", None)
        .await
        .unwrap();
    assert_eq!(read.content, format!("{}changed\n", FILES[0].1));
    assert!(
        ws.matches_checkpoint(&s, Point::After(t.clone()))
            .await
            .unwrap()
    );
    ws.checkpoint_id(&s, Point::Checkpoint(after.id.clone()))
        .await
        .unwrap();
    h.assert_nothing_ran("reading at a checkpoint");

    let out = ws.revert_to_turn(&s, &t, None).await.unwrap();
    for (name, content) in FILES {
        assert_eq!(r.read(name), content.as_bytes(), "{name}");
    }
    assert!(!r.exists("new.t"));
    h.assert_nothing_ran("the revert");
    let safety = out.safety.unwrap();
    ws.restore_safety(&s, &safety.git_ref).await.unwrap();
    assert_eq!(r.read("b.p"), format!("{}changed\n", FILES[1].1).as_bytes());
    h.assert_nothing_ran("restoring the safety snapshot");

    let fork = session();
    ws.share_checkpoints(&s, &fork, vec![after.id.clone()])
        .await
        .unwrap();
    ws.delete_checkpoints(&fork).await.unwrap();
    h.assert_nothing_ran("sharing and deleting checkpoints");

    // Worktrees: one from the base commit, one from a checkpoint.
    let data = r.home.join("data");
    let req = |name: &str| WorktreeRequest {
        name: name.to_owned(),
        branch: None,
        base_ref: None,
    };
    let w1 = ws.create_worktree(&data, req("w1")).await.unwrap();
    let w1 = PathBuf::from(w1.path);
    for (name, content) in FILES {
        assert_eq!(std::fs::read(w1.join(name)).unwrap(), content.as_bytes());
    }
    h.assert_nothing_ran("creating a worktree");
    let w2 = ws
        .create_worktree_at(&data, req("w2"), &s, Point::After(t.clone()))
        .await
        .unwrap();
    let w2 = PathBuf::from(w2.path);
    assert_eq!(
        std::fs::read(w2.join("e.w")).unwrap(),
        format!("{}changed\n", FILES[4].1).as_bytes()
    );
    h.assert_nothing_ran("creating a worktree at a checkpoint");
    assert_eq!(ws.list_worktrees().await.unwrap().len(), 3);

    // A session in the worktree, where the branch-only driver applies.
    let wws = r.ws_at(&w1).await;
    let (ws_s, ws_t) = (session(), turn());
    wws.checkpoint(&ws_s, &ws_t, Side::Before).await.unwrap();
    std::fs::write(w1.join("e.w"), "edited in the worktree\n").unwrap();
    wws.checkpoint(&ws_s, &ws_t, Side::After).await.unwrap();
    wws.diff(&ws_s, Point::Start, Point::Now, None)
        .await
        .unwrap();
    wws.revert_to_turn(&ws_s, &ws_t, None).await.unwrap();
    assert_eq!(
        std::fs::read(w1.join("e.w")).unwrap(),
        FILES[4].1.as_bytes()
    );
    h.assert_nothing_ran("a session in the worktree");

    // Clean, so removed without force (git checks it with `status`).
    let removed = ws.remove_worktree(&data, &w1, false).await.unwrap();
    assert!(removed.branch_deleted);
    ws.remove_worktree(&data, &w2, true).await.unwrap();
    h.assert_nothing_ran("removing worktrees");

    // Scoped listing, reading and search use no git, but run them anyway.
    ws.fs_list("").await.unwrap();
    ws.fs_read("a.t", None).await.unwrap();
    let found = ws
        .fs_search("a.t", FsSearchKind::Files, None)
        .await
        .unwrap();
    assert!(!found.matches.is_empty());
    ws.fs_search("changed", FsSearchKind::Content, None)
        .await
        .unwrap();
    h.assert_nothing_ran("scoped file access");
}

/// Plain git in the same repository runs the planted programs.
fn control(h: &Hostile) {
    let r = &h.r;
    r.write("a.t", "touched by the control\n");
    // The planted filters are not real filters, so these may fail; what
    // matters is what they ran.
    plain_git(r, &r.root, &["add", "-A"]);
    plain_git(
        r,
        &r.root,
        &["commit", "-q", "--no-verify", "-m", "control"],
    );
    plain_git(r, &r.root, &["hook", "run", "pre-commit"]);
    let ran = h.ran();
    for expected in ["clean", "process", "fsmonitor"] {
        assert!(
            ran.lines().any(|l| l == expected),
            "the control did not run `{expected}`: {ran}"
        );
    }
    assert!(ran.contains("hook-pre-commit"), "{ran}");
}

#[tokio::test]
async fn hooks_in_the_git_directory_never_run() {
    let h = Hostile::new(Hooks::GitDir);
    exercise(&h).await;
    control(&h);
}

#[tokio::test]
async fn hooks_in_core_hooks_path_never_run() {
    let h = Hostile::new(Hooks::HooksPath);
    exercise(&h).await;
    control(&h);
}
