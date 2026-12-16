//! Clone, fetch and fast-forward, status, push, `gh` and time limits, on
//! local bare repositories and scripts standing in for `gh`. No network.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ac_workspace::{Forward, NetLimits, OriginCache, PullRequestSpec, RemoteError, RemoteGit};
use common::{TestRepo, set_exec};

/// A repository with a bare `origin` it has pushed `main` to.
struct Setup {
    repo: TestRepo,
    bare: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let repo = TestRepo::new();
        let bare = repo.home.parent().unwrap().join("origin.git");
        repo.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        repo.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
        repo.git(&["push", "-q", "-u", "origin", "main"]);
        Self { repo, bare }
    }

    fn remote(&self) -> RemoteGit {
        RemoteGit {
            git: self.repo.git.clone(),
            gh: None,
            limits: NetLimits::default(),
        }
    }

    /// A second clone, to make commits the first one lacks.
    fn other_clone(&self) -> PathBuf {
        let dir = self.repo.home.parent().unwrap().join("other");
        self.repo.git(&[
            "clone",
            "-q",
            self.bare.to_str().unwrap(),
            dir.to_str().unwrap(),
        ]);
        dir
    }
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    set_exec(&p, true);
    p
}

#[test]
fn clone_and_origin() {
    let s = Setup::new();
    let target = s.repo.home.parent().unwrap().join("clone");
    s.remote()
        .clone_into(s.bare.to_str().unwrap(), &target)
        .unwrap();
    assert!(target.join("README.md").exists());
    let origin = s.remote().origin(&target).unwrap().unwrap();
    assert_eq!(
        origin.key,
        s.bare.to_str().unwrap().trim_end_matches(".git")
    );
    // The cache reads the same, and sees a change of remote.
    let cache = OriginCache::new();
    assert_eq!(cache.get(&s.repo.git, &target), Some(origin));
    s.repo.git_in(
        &target,
        &["remote", "set-url", "origin", "git@github.com:me/x.git"],
    );
    let again = cache.get(&s.repo.git, &target).unwrap();
    assert_eq!(again.key, "github.com/me/x");
    // A plain directory has none.
    let plain = s.repo.home.parent().unwrap().join("plain");
    std::fs::create_dir(&plain).unwrap();
    assert_eq!(cache.get(&s.repo.git, &plain), None);
}

#[test]
fn a_failing_clone_never_shows_credentials() {
    let s = Setup::new();
    let fake = script(
        &s.repo.home,
        "git",
        "case \"$*\" in *clone*) ;; *) exit 1 ;; esac\n\
         echo \"Cloning into $7\" >&2\n\
         echo \"fatal: unable to access '$6': The requested URL returned error: 403\" >&2\n\
         echo \"remote: user alice with password hunter2 is not allowed\" >&2\n\
         exit 128",
    );
    let mut r = s.remote();
    r.git.program = fake;
    let target = s.repo.home.parent().unwrap().join("clone");
    let e = r
        .clone_into("https://alice:hunter2@example.invalid/r.git", &target)
        .unwrap_err();
    let shown = format!("{e} {} {:?}", e.sentence(), e.to_error_object());
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(!shown.contains("alice"), "{shown}");
    assert!(shown.contains("403"), "{shown}");
    assert!(matches!(e, RemoteError::Failed { .. }));
}

#[test]
fn status_counts() {
    let s = Setup::new();
    let r = s.remote();
    let st = r.status(&s.repo.root).unwrap();
    assert!(st.git);
    assert_eq!(st.branch.as_deref(), Some("main"));
    assert!(st.published);
    assert_eq!((st.changed, st.ahead, st.behind), (0, Some(0), Some(0)));
    assert!(!st.has_work());
    // Two changed files (one untracked, in a new directory), one commit
    // ahead.
    s.repo.write("a.txt", "a\n");
    s.repo.git(&["add", "a.txt"]);
    s.repo.git(&["commit", "-q", "-m", "a"]);
    s.repo.write("README.md", "changed\n");
    s.repo.write("new/b.txt", "b\n");
    // One commit behind, as the local copy of the remote knows.
    let other = s.other_clone();
    std::fs::write(other.join("c.txt"), "c\n").unwrap();
    s.repo.git_in(&other, &["add", "c.txt"]);
    s.repo.git_in(&other, &["commit", "-q", "-m", "c"]);
    s.repo.git_in(&other, &["push", "-q", "origin", "main"]);
    s.repo.git(&["fetch", "-q", "origin"]);
    let st = r.status(&s.repo.root).unwrap();
    assert_eq!((st.changed, st.ahead, st.behind), (2, Some(1), Some(1)));
    assert!(st.has_work());
    // An unpublished branch.
    s.repo.git(&["switch", "-q", "-c", "topic"]);
    let st = r.status(&s.repo.root).unwrap();
    assert!(!st.published);
    assert_eq!((st.ahead, st.behind, st.unpushed), (None, None, 1));
    // Not a repository.
    let plain = TestRepo::plain();
    assert!(!r.status(&plain.root).unwrap().git);
}

#[test]
fn push_commits_and_pushes() {
    let s = Setup::new();
    let r = s.remote();
    // Nothing to do.
    let a = r.push(&s.repo.root, "nothing");
    assert_eq!(a.branch.as_deref(), Some("main"));
    assert_eq!(a.commit, None);
    assert!(!a.result.unwrap());
    // Uncommitted changes: committed with the message, then pushed.
    s.repo.write("x.txt", "x\n");
    let a = r.push(&s.repo.root, "Add x");
    let commit = a.commit.clone().unwrap();
    assert!(a.result.unwrap());
    assert_eq!(s.repo.git(&["log", "-1", "--format=%s"]).trim(), "Add x");
    let remote_head = s
        .repo
        .git(&["--git-dir", s.bare.to_str().unwrap(), "rev-parse", "main"]);
    assert_eq!(remote_head.trim(), commit);
    // A commit only: pushed, nothing committed.
    s.repo.write("y.txt", "y\n");
    s.repo.git(&["add", "y.txt"]);
    s.repo.git(&["commit", "-q", "-m", "y"]);
    let a = r.push(&s.repo.root, "unused");
    assert_eq!(a.commit, None);
    assert!(a.result.unwrap());
    // A new branch is published under its own name and tracks it.
    s.repo.git(&["switch", "-q", "-c", "feature"]);
    s.repo.write("z.txt", "z\n");
    let a = r.push(&s.repo.root, "z");
    assert!(a.result.unwrap());
    assert_eq!(
        s.repo
            .git(&["rev-parse", "--abbrev-ref", "feature@{upstream}"])
            .trim(),
        "origin/feature"
    );
}

#[test]
fn a_published_session_can_push_existing_commits_to_main_without_moving_other_branches() {
    let s = Setup::new();
    let r = s.remote();
    let dir = &s.repo.root;
    s.repo.git(&["switch", "-q", "-c", "session"]);
    s.repo.git(&["config", "rebase.updateRefs", "true"]);
    s.repo.write("session.txt", "mine\n");
    let published = r.push(dir, "session work").commit.unwrap();
    s.repo.git(&["branch", "keep"]);
    let other = s.other_clone();
    s.repo
        .git_in(&other, &["commit", "-q", "--allow-empty", "-m", "new main"]);
    s.repo.git_in(&other, &["push", "-q", "origin", "main"]);

    let st = r.status(dir).unwrap();
    assert!(!st.has_work());
    let out = r.outgoing_to_main(dir, &st, true).unwrap();
    assert_eq!(out.unpushed, 1);
    assert_eq!(out.commits[0].id, published);

    let attempt = r.push_to_main(dir, "unused", "session");
    assert!(attempt.result.unwrap());
    assert_eq!(attempt.commit, None);
    let tip = s.repo.git(&["rev-parse", "HEAD"]);
    assert_ne!(tip.trim(), published);
    assert_eq!(s.repo.git_in(&s.bare, &["rev-parse", "main"]), tip);
    assert_eq!(
        s.repo.git_in(&s.bare, &["rev-parse", "session"]).trim(),
        published
    );
    assert_eq!(s.repo.git(&["rev-parse", "keep"]).trim(), published);
    assert_eq!(
        s.repo
            .git(&["rev-parse", "--abbrev-ref", "@{upstream}"])
            .trim(),
        "origin/session"
    );
}

#[test]
fn pushing_to_main_refuses_a_different_checkout_or_a_pending_operation_before_staging() {
    let s = Setup::new();
    let r = s.remote();
    let dir = &s.repo.root;
    s.repo.write("file.txt", "mine\n");
    let switched = r.push_to_main(dir, "unused", "session");
    assert!(matches!(switched.result, Err(RemoteError::State(_))));
    s.repo.git(&["switch", "-q", "-c", "session"]);
    let pending = dir.join(".git/rebase-merge");
    std::fs::create_dir(&pending).unwrap();
    let blocked = r.push_to_main(dir, "unused", "session");
    assert!(matches!(blocked.result, Err(RemoteError::State(_))));
    assert!(pending.exists());
    assert_eq!(s.repo.git(&["status", "--porcelain"]).trim(), "?? file.txt");
}

#[test]
fn a_push_the_remote_refuses_is_a_conflict() {
    let s = Setup::new();
    let other = s.other_clone();
    std::fs::write(other.join("c.txt"), "c\n").unwrap();
    s.repo.git_in(&other, &["add", "c.txt"]);
    s.repo.git_in(&other, &["commit", "-q", "-m", "c"]);
    s.repo.git_in(&other, &["push", "-q", "origin", "main"]);
    s.repo.write("mine.txt", "mine\n");
    let a = s.remote().push(&s.repo.root, "mine");
    // The commit was made before the push was refused.
    assert!(a.commit.is_some());
    let e = a.result.unwrap_err();
    assert!(matches!(e, RemoteError::Conflict { .. }), "{e:?}");
    assert_eq!(e.to_error_object().code, ac_protocol::ErrorCode::CONFLICT);
}

#[test]
fn push_needs_an_origin_and_a_branch() {
    let repo = TestRepo::new();
    let r = RemoteGit {
        git: repo.git.clone(),
        ..RemoteGit::default()
    };
    let e = r.push(&repo.root, "m").result.unwrap_err();
    assert!(matches!(e, RemoteError::State(_)), "{e:?}");
    repo.git(&["checkout", "-q", "--detach"]);
    let e = r.push(&repo.root, "m").result.unwrap_err();
    assert!(e.to_string().contains("detached"), "{e}");
}

#[test]
fn fetch_forwards_only_a_clean_branch_that_is_behind() {
    let s = Setup::new();
    let r = s.remote();
    assert_eq!(
        r.fetch_and_forward(&s.repo.root).unwrap(),
        Forward::UpToDate
    );
    let other = s.other_clone();
    let commit = |name: &str| {
        std::fs::write(other.join(name), "x\n").unwrap();
        s.repo.git_in(&other, &["add", name]);
        s.repo.git_in(&other, &["commit", "-q", "-m", name]);
        s.repo.git_in(&other, &["push", "-q", "origin", "main"]);
    };
    // Behind and clean: forwarded.
    commit("one.txt");
    assert_eq!(
        r.fetch_and_forward(&s.repo.root).unwrap(),
        Forward::Forwarded
    );
    assert!(s.repo.exists("one.txt"));
    // Behind and dirty: left alone.
    commit("two.txt");
    s.repo.write("README.md", "dirty\n");
    assert_eq!(r.fetch_and_forward(&s.repo.root).unwrap(), Forward::Dirty);
    assert!(!s.repo.exists("two.txt"));
    // Diverged: left alone.
    s.repo.git(&["commit", "-q", "-am", "local"]);
    assert_eq!(
        r.fetch_and_forward(&s.repo.root).unwrap(),
        Forward::Diverged
    );
    assert!(!s.repo.exists("two.txt"));
    // An unreachable remote fails the fetch.
    s.repo.git(&[
        "remote",
        "set-url",
        "origin",
        "/nonexistent/agentcode/remote.git",
    ]);
    assert!(r.fetch_and_forward(&s.repo.root).is_err());
}

#[test]
fn a_hanging_program_is_stopped_with_its_children() {
    let s = Setup::new();
    let pidfile = s.repo.home.join("child.pid");
    let fake = script(
        &s.repo.home,
        "git",
        &format!(
            "case \"$*\" in *fetch*) sleep 60 & echo $! > {}; wait ;; *) exec git \"$@\" ;; esac",
            pidfile.display()
        ),
    );
    let mut r = s.remote();
    r.git.program = fake;
    r.limits.fetch = Duration::from_millis(500);
    let started = Instant::now();
    let e = r.fetch_and_forward(&s.repo.root).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(matches!(e, RemoteError::TimedOut { .. }), "{e:?}");
    assert!(e.to_string().contains("took longer"), "{e}");
    // The grandchild went with the group.
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    let alive = std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(!alive, "the child {pid} is still running");
}

#[test]
fn network_commands_get_no_prompts() {
    let s = Setup::new();
    let out = s.repo.home.join("env.txt");
    let fake = script(
        &s.repo.home,
        "git",
        &format!(
            "case \"$*\" in *fetch*) env > {}; [ -t 0 ] && echo tty >> {}; exit 1 ;; \
             *) exec git \"$@\" ;; esac",
            out.display(),
            out.display()
        ),
    );
    let mut r = s.remote();
    r.git.program = fake;
    let _ = r.fetch_and_forward(&s.repo.root);
    let env = std::fs::read_to_string(&out).unwrap();
    assert!(env.contains("GIT_TERMINAL_PROMPT=0"), "{env}");
    assert!(
        env.contains("GIT_SSH_COMMAND=ssh -o BatchMode=yes"),
        "{env}"
    );
    assert!(!env.contains("tty"));
    // A user's own SSH command is kept.
    let mut r = s.remote();
    r.git.program = s.repo.home.join("git");
    r.git
        .env
        .push(("GIT_SSH_COMMAND".into(), "ssh -i /k".into()));
    let _ = r.fetch_and_forward(&s.repo.root);
    let env = std::fs::read_to_string(&out).unwrap();
    assert!(env.contains("GIT_SSH_COMMAND=ssh -i /k"), "{env}");
}

#[test]
fn pull_requests_through_gh() {
    let s = Setup::new();
    let log = s.repo.home.join("gh.log");
    let gh = script(
        &s.repo.home,
        "gh",
        &format!(
            "echo \"$@\" >> {log}\n\
             case \"$1 $2\" in\n\
             'pr list') if [ -f {open} ]; then echo '[{{\"url\":\"https://github.com/me/app/pull/7\"}}]'; else echo '[]'; fi ;;\n\
             'pr create') touch {open}; echo 'https://github.com/me/app/pull/7' ;;\n\
             *) exit 1 ;;\n\
             esac",
            log = log.display(),
            open = s.repo.home.join("open").display(),
        ),
    );
    let mut r = s.remote();
    r.gh = Some(gh);
    assert_eq!(
        r.open_pull_request(&s.repo.root, "me/app", "topic")
            .unwrap(),
        None
    );
    let url = r
        .create_pull_request(
            &s.repo.root,
            &PullRequestSpec {
                repo: "me/app",
                branch: "topic",
                title: "A title",
                body: "",
                draft: true,
            },
        )
        .unwrap();
    assert_eq!(url, "https://github.com/me/app/pull/7");
    assert_eq!(
        r.open_pull_request(&s.repo.root, "me/app", "topic")
            .unwrap()
            .as_deref(),
        Some("https://github.com/me/app/pull/7")
    );
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.contains("pr create --repo me/app --head topic --title A title --body  --draft"),
        "{calls}"
    );
}

#[test]
fn init_and_github_create() {
    let s = Setup::new();
    let dir = s.repo.home.parent().unwrap().join("fresh");
    std::fs::create_dir(&dir).unwrap();
    // `gh repo create` stands in: adds the bare repository as origin and
    // pushes.
    let gh = script(
        &s.repo.home,
        "gh",
        &format!(
            "git remote add origin {} && git push -q -u origin HEAD",
            s.bare.display()
        ),
    );
    let mut r = s.remote();
    r.gh = Some(gh);
    r.init(&dir).unwrap();
    r.first_commit(&dir).unwrap();
    r.github_create(&dir, "fresh", false).unwrap();
    let origin = r.origin(&dir).unwrap().unwrap();
    assert_eq!(
        origin.key,
        s.bare.to_str().unwrap().trim_end_matches(".git")
    );
    let st = r.status(&dir).unwrap();
    assert!(st.published);
}
