//! A project checkout with a local bare repository as its `origin`, a
//! script standing in for `gh`, and a test server on them. No network: the
//! remotes are directories, and `gh` is never the real one.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

pub mod recorder;

use std::path::{Path, PathBuf};
use std::process::Command;

use ac_server::config::{Limits, ProjectsSettings};
use ac_server::testing::{TestServer, TestServerBuilder};

use crate::common::git::Repo;

/// Inspect committed state independently of any subscribing client.
pub async fn stored(ts: &TestServer, sid: &ac_protocol::SessionId) -> ac_protocol::model::Session {
    ts.server
        .store()
        .session(sid.clone())
        .await
        .unwrap()
        .unwrap()
}

pub struct Remote {
    pub repo: Repo,
    /// The bare `origin`.
    pub bare: PathBuf,
    /// The temporary directory everything is in.
    pub base: PathBuf,
    /// The server's home directory.
    pub home: PathBuf,
}

impl Remote {
    /// A repository on `main` with one commit, pushed to a bare `origin`
    /// that it tracks.
    pub fn new() -> Self {
        let repo = Repo::new();
        let base = repo.root.parent().unwrap().to_path_buf();
        let bare = base.join("origin.git");
        repo.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        repo.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
        repo.git(&["push", "-q", "-u", "origin", "main"]);
        let home = base.join("home");
        Self {
            repo,
            bare,
            base,
            home,
        }
    }

    /// Runs git in `dir` with the test's isolated configuration.
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .envs(self.repo.git.env.iter().map(|(k, v)| (k, v)))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// The commit `origin` has for `branch`, if any.
    pub fn remote_head(&self, branch: &str) -> Option<String> {
        let out = Command::new("git")
            .args([
                "--git-dir",
                self.bare.to_str().unwrap(),
                "rev-parse",
                "--verify",
                "-q",
            ])
            .arg(format!("refs/heads/{branch}"))
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// Pushes a commit adding `file` to `origin`'s `main` from another
    /// clone, so the project's checkout is behind.
    pub fn commit_elsewhere(&self, file: &str) {
        let other = self.base.join("elsewhere");
        if !other.exists() {
            self.git_in(
                &self.base,
                &["clone", "-q", self.bare.to_str().unwrap(), "elsewhere"],
            );
        }
        self.git_in(&other, &["pull", "-q", "--ff-only"]);
        std::fs::write(other.join(file), "elsewhere\n").unwrap();
        self.git_in(&other, &["add", file]);
        self.git_in(&other, &["commit", "-q", "-m", file]);
        self.git_in(&other, &["push", "-q", "origin", "main"]);
    }

    /// Writes an executable script.
    pub fn script(&self, name: &str, body: &str) -> PathBuf {
        let p = self.base.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    /// Limits with `[projects]` pointing at `gh` (a path, or one that does
    /// not exist) and new projects made under `<base>/code`.
    pub fn limits(&self, gh: Option<&Path>) -> Limits {
        Limits {
            projects: ProjectsSettings {
                dir: self.base.join("code").to_string_lossy().into_owned(),
                gh: gh.map_or_else(
                    || self.base.join("no-gh").to_string_lossy().into_owned(),
                    |g| g.to_string_lossy().into_owned(),
                ),
                fetch: true,
            },
            ..Limits::default()
        }
    }

    /// A test server on the checkout, with `limits`.
    pub fn server(&self, limits: Limits) -> TestServerBuilder {
        self.repo
            .server()
            .limits(limits)
            .home_dir(self.home.to_string_lossy().into_owned())
    }
}
