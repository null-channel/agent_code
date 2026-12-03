//! Temporary git repositories with an isolated git configuration: no global
//! or system config, a fixed author and date.

#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use ac_protocol::{SessionId, TurnId};
use ac_workspace::{FsLimits, GitConfig, Workspace, WorkspaceOptions};
use tempfile::TempDir;

pub struct TestRepo {
    _dir: TempDir,
    pub home: PathBuf,
    pub root: PathBuf,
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
        ("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z".into()),
        ("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z".into()),
    ]
    .into_iter()
    .map(|(k, v)| (OsString::from(k), v))
    .collect()
}

impl TestRepo {
    /// A directory that is not a git repository.
    pub fn plain() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let home = base.join("home");
        let root = base.join("project");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let git = GitConfig {
            program: "git".into(),
            env: isolated_env(&base, &home),
        };
        Self {
            _dir: dir,
            home,
            root,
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

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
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

    pub fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.root, args)
    }

    pub fn write(&self, rel: &str, content: impl AsRef<[u8]>) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.path(rel)).unwrap()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).symlink_metadata().is_ok()
    }

    pub fn remove(&self, rel: &str) {
        std::fs::remove_file(self.path(rel)).unwrap();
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

    pub fn options_with(&self, fs: FsLimits) -> WorkspaceOptions {
        WorkspaceOptions {
            git: self.git.clone(),
            fs,
        }
    }

    pub async fn ws(&self) -> Workspace {
        Workspace::open(&self.root, self.options()).await.unwrap()
    }

    pub async fn ws_at(&self, dir: &Path) -> Workspace {
        Workspace::open(dir, self.options()).await.unwrap()
    }

    /// Everything that a checkpoint must not change, as one string.
    pub fn user_state(&self) -> String {
        let index = std::fs::read(self.root.join(".git/index")).unwrap_or_default();
        let logs = list_tree(&self.root.join(".git/logs"));
        format!(
            "index={:?}\nhead={}\nbranch={}\nstatus={}\nstash={}\nreflog={}\nlogs={logs:?}",
            index,
            self.git(&["rev-parse", "HEAD"]),
            self.git(&["symbolic-ref", "HEAD"]),
            self.git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"]),
            self.git(&["stash", "list"]),
            self.git(&["reflog", "--all"]),
        )
    }
}

/// Every file under `dir`, relative, sorted.
pub fn list_tree(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                walk(base, &p, out);
            } else {
                out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

pub fn session() -> SessionId {
    SessionId::generate()
}

pub fn turn() -> TurnId {
    TurnId::generate()
}

#[cfg(unix)]
pub fn symlink(target: &str, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(unix)]
pub fn set_exec(path: &Path, exec: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mut p = std::fs::metadata(path).unwrap().permissions();
    p.set_mode(if exec { 0o755 } else { 0o644 });
    std::fs::set_permissions(path, p).unwrap();
}

#[cfg(unix)]
pub fn is_exec(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o111 != 0
}

/// Writes an executable shell script.
#[cfg(unix)]
pub fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Runs git in `dir` as a person would, without this crate's overrides,
/// ignoring whether it succeeds.
pub fn plain_git(r: &TestRepo, dir: &Path, args: &[&str]) {
    let _ = Command::new("git")
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .envs(r.git.env.iter().map(|(k, v)| (k, v)))
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
}
