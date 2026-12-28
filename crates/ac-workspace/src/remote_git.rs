//! [`RemoteGit`]: git and `gh` for a project's remote. Making a project
//! (`git init`, `git clone`, `gh repo create`) is in `create.rs`; fetching,
//! status and push in `branch.rs`; pull requests in `pull.rs`.
//!
//! Every method blocks: call it on a blocking thread. Commands that may
//! reach the network run as `net.rs` describes, with the limits in
//! [`NetLimits`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::git::GitConfig;
use crate::net::{self, BATCH_SSH, Ran, Run};
use crate::remote_error::RemoteError;

/// How long each kind of command may take before it is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetLimits {
    /// `git clone` (default 15 minutes).
    pub clone: Duration,
    /// `git fetch` and other short network reads (default 10 seconds).
    pub fetch: Duration,
    /// `git push`, a commit, `gh` (default 2 minutes).
    pub push: Duration,
}

impl Default for NetLimits {
    fn default() -> Self {
        Self {
            clone: Duration::from_secs(15 * 60),
            fetch: Duration::from_secs(10),
            push: Duration::from_secs(120),
        }
    }
}

/// Git and `gh` for remotes.
#[derive(Debug, Clone, Default)]
pub struct RemoteGit {
    /// How to run git (its program and extra environment).
    pub git: GitConfig,
    /// The `gh` program, when it was found.
    pub gh: Option<PathBuf>,
    /// Time limits.
    pub limits: NetLimits,
}

/// Whether a command may reach the network (and so needs the SSH setting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Local,
    Network,
}

impl RemoteGit {
    /// Runs git in `cwd`, with `env` set over the defaults. Returns what it
    /// printed whatever its exit.
    pub(crate) fn git_ran<S: AsRef<std::ffi::OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        limit: Duration,
        (reach, env): (Reach, &[(&str, &str)]),
        secrets: &[String],
    ) -> Result<Ran, RemoteError> {
        let mut extra: Vec<(&str, &str)> = env.to_vec();
        if reach == Reach::Network && !self.ssh_chosen(cwd) {
            extra.push(("GIT_SSH_COMMAND", BATCH_SSH));
        }
        let mut full: Vec<OsString> = vec!["-c".into(), "core.askPass=".into()];
        full.extend(args.iter().map(|a| a.as_ref().to_owned()));
        let what = what("git", args);
        net::run(Run {
            program: self.git.program.as_os_str(),
            cwd,
            args: full,
            env: net::git_env(&self.git, &extra),
            limit,
            what,
            secrets,
        })
    }

    /// Runs git in `cwd`; its standard output, or [`RemoteError::Failed`].
    pub(crate) fn git<S: AsRef<std::ffi::OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        limit: Duration,
        reach: Reach,
    ) -> Result<String, RemoteError> {
        let w = what("git", args);
        self.git_ran(cwd, args, limit, (reach, &[]), &[])?.ok(&w)
    }

    /// Runs git in `cwd`; `Some(stdout)` on success, `None` on a non-zero
    /// exit (for commands whose failure is an answer).
    pub(crate) fn git_probe<S: AsRef<std::ffi::OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
    ) -> Result<Option<String>, RemoteError> {
        let ran = self.git_ran(cwd, args, self.limits.push, (Reach::Local, &[]), &[])?;
        Ok(ran.success.then(|| ran.stdout.trim_end().to_owned()))
    }

    /// Runs `gh` in `cwd`; its standard output, or
    /// [`RemoteError::Failed`]. `gh` runs git itself, so it gets the same
    /// environment.
    pub(crate) fn gh<S: AsRef<std::ffi::OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
    ) -> Result<String, RemoteError> {
        self.gh_with_limit(cwd, args, self.limits.push)
    }

    pub(crate) fn gh_with_limit<S: AsRef<std::ffi::OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        limit: Duration,
    ) -> Result<String, RemoteError> {
        let gh = self
            .gh
            .as_ref()
            .ok_or_else(|| RemoteError::State("the `gh` program was not found".to_owned()))?;
        let mut extra: Vec<(&str, &str)> = Vec::new();
        if !self.ssh_chosen(cwd) {
            extra.push(("GIT_SSH_COMMAND", BATCH_SSH));
        }
        let w = what("gh", args);
        net::run(Run {
            program: gh.as_os_str(),
            cwd,
            args: args.iter().map(|a| a.as_ref().to_owned()).collect(),
            env: net::git_env(&self.git, &extra),
            limit,
            what: w.clone(),
            secrets: &[],
        })?
        .ok(&w)
    }

    /// True when the user chose an SSH command: in the environment, or
    /// `core.sshCommand` in the configuration seen from `cwd`.
    fn ssh_chosen(&self, cwd: &Path) -> bool {
        if net::ssh_chosen_in_env(&self.git) {
            return true;
        }
        let ran = net::run(Run {
            program: self.git.program.as_os_str(),
            cwd,
            args: ["config", "--get", "core.sshCommand"]
                .iter()
                .map(OsString::from)
                .collect(),
            env: net::git_env(&self.git, &[]),
            limit: self.limits.fetch,
            what: "git config".to_owned(),
            secrets: &[],
        });
        matches!(ran, Ok(r) if r.success && !r.stdout.trim().is_empty())
    }
}

/// `git clone`, `gh pr create`: the program and its first two words that
/// are not options, for messages. Never the URL or a message.
fn what<S: AsRef<std::ffi::OsStr>>(program: &str, args: &[S]) -> String {
    let words: Vec<String> = args
        .iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned())
        .filter(|a| !a.starts_with('-'))
        .take(if program == "gh" { 2 } else { 1 })
        .collect();
    let mut out = program.to_owned();
    for w in words {
        if w.contains(['/', ':', '@', ' ']) {
            break;
        }
        out.push(' ');
        out.push_str(&w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_the_command_only() {
        assert_eq!(
            what("git", &["clone", "--", "https://u:p@h/x"]),
            "git clone"
        );
        assert_eq!(
            what("gh", &["pr", "create", "--title", "t"]),
            "gh pr create"
        );
        assert_eq!(what("git", &["--quiet", "fetch"]), "git fetch");
    }
}
