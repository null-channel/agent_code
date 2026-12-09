//! What a push would commit and send, listed before it runs
//! (`RemoteGit::outgoing`), on a local bare repository. No network.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

mod common;

use std::path::PathBuf;

use ac_workspace::{MAX_OUTGOING_COMMITS, NetLimits, Outgoing, RemoteGit};
use common::TestRepo;

/// A repository with a bare `origin` it has pushed `main` to.
struct Setup {
    repo: TestRepo,
}

impl Setup {
    fn new() -> Self {
        let repo = TestRepo::new();
        let bare: PathBuf = repo.home.parent().unwrap().join("origin.git");
        repo.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        repo.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
        repo.git(&["push", "-q", "-u", "origin", "main"]);
        Self { repo }
    }

    fn remote(&self) -> RemoteGit {
        RemoteGit {
            git: self.repo.git.clone(),
            gh: None,
            limits: NetLimits::default(),
        }
    }

    fn outgoing(&self) -> Outgoing {
        let r = self.remote();
        let st = r.status(&self.repo.root).unwrap();
        r.outgoing(&self.repo.root, &st).unwrap()
    }

    fn commit(&self, subject: &str) -> String {
        self.repo
            .git(&["commit", "-q", "--allow-empty", "-m", subject]);
        self.repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
}

#[test]
fn nothing_goes_out_of_a_pushed_clean_checkout() {
    let s = Setup::new();
    assert_eq!(s.outgoing(), Outgoing::default());
}

#[test]
fn files_are_listed_with_what_happened_to_them() {
    let s = Setup::new();
    s.repo.write("a kept.txt", "one\n");
    s.repo.write("b-gone.txt", "two\n");
    s.repo.git(&["add", "-A"]);
    s.repo.git(&["commit", "-q", "-m", "two files"]);
    s.repo.git(&["push", "-q", "origin", "main"]);

    // Changed in the working tree only, so its entry starts with a space.
    s.repo.write("a kept.txt", "one more\n");
    s.repo.remove("b-gone.txt");
    s.repo.write("dir/new.txt", "new\n");
    s.repo.write("staged.txt", "staged\n");
    s.repo.git(&["add", "staged.txt"]);

    let out = s.outgoing();
    let got: Vec<(&str, &str)> = out
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.change.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("a kept.txt", "modified"),
            ("b-gone.txt", "deleted"),
            ("dir/new.txt", "added"),
            ("staged.txt", "added"),
        ],
        "sorted by path"
    );
    assert!(out.commits.is_empty());
    assert_eq!(out.unpushed, 0);
}

#[test]
fn a_published_branch_sends_the_commits_its_remote_copy_lacks() {
    let s = Setup::new();
    let first = s.commit("First of two");
    let second = s.commit("Second of two");
    let out = s.outgoing();
    assert_eq!(out.unpushed, 2);
    let got: Vec<(&str, &str)> = out
        .commits
        .iter()
        .map(|c| (c.id.as_str(), c.subject.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (second.as_str(), "Second of two"),
            (first.as_str(), "First of two")
        ],
        "newest first"
    );
    let author = s.repo.git(&["log", "-1", "--format=%an"]);
    assert_eq!(out.commits[0].author, author.trim());
    let seconds: i64 = s
        .repo
        .git(&["log", "-1", "--format=%at"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(
        out.commits[0].at,
        ac_protocol::Timestamp::from_unix_millis(seconds * 1000).unwrap()
    );

    // Pushed: nothing is left to send.
    s.repo.git(&["push", "-q", "origin", "main"]);
    assert_eq!(s.outgoing(), Outgoing::default());
}

#[test]
fn a_new_branch_sends_only_what_origin_does_not_have() {
    let s = Setup::new();
    s.repo.git(&["switch", "-q", "-c", "feature"]);
    let mine = s.commit("Only on the branch");
    let out = s.outgoing();
    assert_eq!(out.unpushed, 1);
    assert_eq!(out.commits.len(), 1, "not the history main already has");
    assert_eq!(out.commits[0].id, mine);
}

#[test]
fn a_long_list_of_commits_is_cut_and_still_counted() {
    let s = Setup::new();
    let total = MAX_OUTGOING_COMMITS + 3;
    for n in 0..total {
        s.commit(&format!("Commit {n}"));
    }
    let out = s.outgoing();
    assert_eq!(out.unpushed as usize, total);
    assert_eq!(out.commits.len(), MAX_OUTGOING_COMMITS);
    assert_eq!(out.commits[0].subject, format!("Commit {}", total - 1));
}

#[test]
fn a_directory_outside_git_has_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let r = RemoteGit::default();
    let st = r.status(dir.path()).unwrap();
    assert_eq!(r.outgoing(dir.path(), &st).unwrap(), Outgoing::default());
}
