//! Temporary git repositories with an isolated git configuration, and a
//! test server on the real workspace service.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use ac_server::services::git::GitWorkspace;
use ac_server::testing::{TestServer, TestServerBuilder};
use ac_workspace::{FsLimits, GitConfig, WorkspaceOptions};
use tempfile::TempDir;

pub struct Repo {
    _dir: TempDir,
    pub root: PathBuf,
    pub data: PathBuf,
    pub git: GitConfig,
}

fn isolated_env(base: &Path, home: &Path) -> Vec<(OsString, OsString)> {
    let config = home.join("gitconfig");
    std::fs::write(&config, "").unwrap();
    [
        ("GIT_CONFIG_GLOBAL", config.into_os_string()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("HOME", home.as_os_str().to_owned()),
        ("XDG_CONFIG_HOME", home.join("xdg").into_os_string()),
        ("GIT_CEILING_DIRECTORIES", base.as_os_str().to_owned()),
        ("GIT_AUTHOR_NAME", "Test Author".into()),
        ("GIT_AUTHOR_EMAIL", "author@example.invalid".into()),
        ("GIT_COMMITTER_NAME", "Test Author".into()),
        ("GIT_COMMITTER_EMAIL", "author@example.invalid".into()),
    ]
    .into_iter()
    .map(|(k, v)| (OsString::from(k), v))
    .collect()
}

impl Repo {
    /// A directory that is not a git repository.
    pub fn plain() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let home = base.join("home");
        let root = base.join("project");
        let data = base.join("data");
        for d in [&home, &root, &data] {
            std::fs::create_dir_all(d).unwrap();
        }
        let git = GitConfig {
            program: "git".into(),
            env: isolated_env(&base, &home),
        };
        Self {
            _dir: dir,
            root,
            data,
            git,
        }
    }

    /// A git repository on `main` with one commit holding `README.md`.
    pub fn new() -> Self {
        let r = Self::plain();
        r.git(&["init", "-q", "-b", "main"]);
        r.write("README.md", "hello\n");
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", "initial"]);
        r
    }

    pub fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .envs(self.git.env.iter().map(|(k, v)| (k, v)))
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

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(rel)).ok()
    }

    pub fn options(&self) -> WorkspaceOptions {
        WorkspaceOptions {
            git: self.git.clone(),
            fs: FsLimits {
                global_gitignore: false,
                ..FsLimits::default()
            },
        }
    }

    /// A test server on this repository with the real workspace service.
    pub fn server(&self) -> TestServerBuilder {
        TestServer::builder()
            .project_root(self.root.to_string_lossy().into_owned())
            .workspace(Arc::new(GitWorkspace::new(&self.data, self.options())))
    }
}
