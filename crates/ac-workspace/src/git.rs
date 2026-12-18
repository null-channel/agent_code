//! Running the `git` program as a child process.
//!
//! Every invocation drops every inherited `GIT_*` variable (those that would
//! redirect git to another repository or index and those that pass
//! configuration), reads neither the global nor the system configuration
//! file, forces the C locale so messages are stable, never prompts, and
//! takes no optional locks (so read-only commands never rewrite the user's
//! index). Only the repository's own configuration applies, and none of it
//! may run a program or reach the network: every invocation carries the
//! overrides described in `harden.rs`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use crate::error::GitError;
use crate::harden;

/// How to run git.
#[derive(Debug, Clone)]
pub struct GitConfig {
    /// The program; `git` (looked up on `PATH`) by default.
    pub program: PathBuf,
    /// Extra environment for every invocation, applied after the defaults.
    /// Tests use it to isolate git from global and system configuration.
    pub env: Vec<(OsString, OsString)>,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            program: PathBuf::from("git"),
            env: Vec::new(),
        }
    }
}

/// The oldest git this crate supports: `worktree list -z` arrived in 2.36.
pub const MIN_GIT_VERSION: (u32, u32) = (2, 36);

/// The file git is told to use as its global configuration: none.
const NULL_DEVICE: &str = harden::NULL_DEVICE;

/// True for an inherited variable that is dropped before running git.
///
/// Every `GIT_*` variable goes: those that point git at another repository,
/// index or object store (`GIT_DIR`, `GIT_INDEX_FILE`, ...), those that pass
/// configuration (`GIT_CONFIG`, `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`
/// with `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>`, `GIT_CONFIG_GLOBAL`,
/// `GIT_CONFIG_SYSTEM`), and those that change how commands behave
/// (pathspec magic, external diff, trace, ssh and askpass helpers). What git
/// needs is set again explicitly in [`Git::command`].
fn is_scrubbed(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|n| n.to_ascii_uppercase().starts_with("GIT_"))
}

/// The inherited variables to remove, from an environment listing.
fn scrubbed_names(inherited: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    inherited
        .into_iter()
        .map(|(k, _)| k)
        .filter(|k| is_scrubbed(k))
        .collect()
}

/// One git invocation being built.
pub(crate) struct Git<'a> {
    config: &'a GitConfig,
    cwd: &'a Path,
    args: Vec<OsString>,
    /// How many leading arguments are this crate's fixed configuration
    /// (left out of error messages).
    fixed: usize,
    env: Vec<(OsString, OsString)>,
    stdin: Option<Vec<u8>>,
    filters: Filters,
}

/// Where the filter drivers to override are listed (see `harden.rs`).
#[derive(Clone)]
enum Filters {
    /// In the command's own directory.
    Here,
    /// In another directory, where a child process of the command runs.
    From(PathBuf),
    /// Skip discovery for commands that cannot invoke file conversion filters.
    Skip,
}

impl<'a> Git<'a> {
    pub(crate) fn new(config: &'a GitConfig, cwd: &'a Path) -> Self {
        let mut args: Vec<OsString> = vec!["-c".into(), "core.quotepath=false".into()];
        args.extend(harden::config_args());
        Self {
            config,
            cwd,
            fixed: args.len(),
            args,
            env: Vec::new(),
            stdin: None,
            filters: Filters::Here,
        }
    }

    /// Lists the filter drivers to override in `dir` instead of the
    /// command's directory, for a command whose child process runs there
    /// (`worktree remove` runs `status` in the worktree) and may see other
    /// configuration (`includeIf "onbranch:..."`).
    pub(crate) fn filters_from(mut self, dir: &Path) -> Self {
        self.filters = Filters::From(dir.to_path_buf());
        self
    }

    /// Only for metadata operations that cannot convert file contents,
    /// such as listing index entries, resolving objects or updating refs.
    /// Keep all other git hardening, including the hook overrides.
    pub(crate) fn no_filters(mut self) -> Self {
        self.filters = Filters::Skip;
        self
    }

    /// The filter drivers the configuration seen from `dir` defines.
    pub(crate) fn filter_drivers(config: &GitConfig, dir: &Path) -> Result<Vec<Vec<u8>>, GitError> {
        let mut list = Git::new(config, dir).args(harden::LIST_FILTERS);
        list.filters = Filters::Skip;
        let (ok, out, status, stderr) = list.run_raw()?;
        // `--get-regexp` exits with 1 when nothing matches (and outside a
        // repository, where only the files this crate turned off remain).
        if ok || (status_code(&status) == Some(1) && stderr.is_empty()) {
            return Ok(harden::parse_filter_drivers(&out));
        }
        Err(GitError::Failed {
            command: list.describe(),
            status,
            stderr,
        })
    }

    pub(crate) fn arg(mut self, a: impl AsRef<OsStr>) -> Self {
        self.args.push(a.as_ref().to_owned());
        self
    }

    pub(crate) fn args<I, S>(mut self, it: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(it.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    pub(crate) fn env(mut self, k: impl AsRef<OsStr>, v: impl AsRef<OsStr>) -> Self {
        self.env
            .push((k.as_ref().to_owned(), v.as_ref().to_owned()));
        self
    }

    /// Uses `index` instead of the repository's index.
    pub(crate) fn index(self, index: &Path) -> Self {
        self.env("GIT_INDEX_FILE", index)
    }

    pub(crate) fn stdin(mut self, data: Vec<u8>) -> Self {
        self.stdin = Some(data);
        self
    }

    fn describe(&self) -> String {
        self.args
            .iter()
            .skip(self.fixed)
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn command(&self) -> Result<Command, GitError> {
        let drivers = match &self.filters {
            Filters::Skip => Vec::new(),
            Filters::Here => Self::filter_drivers(self.config, self.cwd)?,
            Filters::From(dir) => Self::filter_drivers(self.config, dir)?,
        };
        let mut cmd = Command::new(&self.config.program);
        cmd.current_dir(self.cwd);
        for k in scrubbed_names(std::env::vars_os()) {
            cmd.env_remove(k);
        }
        // No global or system configuration file: a user's settings must not
        // change what these commands do. `GitConfig::env` may point
        // `GIT_CONFIG_GLOBAL` somewhere else on purpose.
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
            .env("GIT_CONFIG_COUNT", "0")
            .env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_PAGER", "cat");
        for (k, v) in harden::ENV {
            cmd.env(k, v);
        }
        for (k, v) in &self.config.env {
            cmd.env(k, v);
        }
        // After the caller's environment, so these always apply.
        if !matches!(self.filters, Filters::Skip) {
            let overrides = harden::filter_overrides(&drivers).ok_or_else(|| GitError::Parse {
                command: self.describe(),
                detail: "a filter driver's name cannot be passed to git unchanged".to_owned(),
            })?;
            for (k, v) in overrides {
                cmd.env(k, v);
            }
        }
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        cmd.args(&self.args);
        Ok(cmd)
    }

    fn spawn(&self, stderr: Stdio) -> Result<Child, GitError> {
        let mut cmd = self.command()?;
        cmd.stdout(Stdio::piped())
            .stderr(stderr)
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        cmd.spawn().map_err(|source| GitError::Spawn {
            program: self.config.program.display().to_string(),
            source,
        })
    }

    /// Runs to completion. Returns stdout, or `Failed` on a non-zero exit.
    pub(crate) fn output(self) -> Result<Vec<u8>, GitError> {
        let (ok, out, status, stderr) = self.run_raw()?;
        if ok {
            Ok(out)
        } else {
            Err(GitError::Failed {
                command: self.describe(),
                status,
                stderr,
            })
        }
    }

    /// Runs to completion; stdout as trimmed UTF-8 text.
    pub(crate) fn text(self) -> Result<String, GitError> {
        let out = self.output()?;
        Ok(String::from_utf8_lossy(&out).trim_end().to_owned())
    }

    /// Runs to completion; `Some(stdout)` on success, `None` on a non-zero
    /// exit (for commands whose failure is an answer, like `rev-parse -q`).
    pub(crate) fn probe(self) -> Result<Option<String>, GitError> {
        let (ok, out, _, _) = self.run_raw()?;
        Ok(ok.then(|| String::from_utf8_lossy(&out).trim_end().to_owned()))
    }

    fn run_raw(&self) -> Result<(bool, Vec<u8>, String, String), GitError> {
        let mut child = self.spawn(Stdio::piped())?;
        let pipe_err = |source| GitError::Pipe {
            command: self.describe(),
            source,
        };
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let data = self.stdin.as_deref();
        let (out, err) = std::thread::scope(|s| {
            if let (Some(mut pipe), Some(data)) = (stdin, data) {
                s.spawn(move || {
                    // A child that exits early closes the pipe; its exit
                    // status reports the real problem.
                    let _ = pipe.write_all(data);
                });
            }
            let err_thread = s.spawn(move || {
                let mut buf = Vec::new();
                if let Some(e) = stderr.as_mut() {
                    let _ = e.read_to_end(&mut buf);
                }
                buf
            });
            let mut out = Vec::new();
            let read = match stdout.as_mut() {
                Some(o) => o.read_to_end(&mut out).map(|_| ()),
                None => Ok(()),
            };
            let err = err_thread.join().unwrap_or_default();
            (read.map(|()| out), err)
        });
        let out = out.map_err(pipe_err)?;
        let status = child.wait().map_err(pipe_err)?;
        let stderr = String::from_utf8_lossy(&err).trim().to_owned();
        Ok((status.success(), out, status.to_string(), stderr))
    }

    /// Starts git with stdout readable as a stream. The caller reads what it
    /// needs and then calls [`Streamed::finish`].
    pub(crate) fn stream(self) -> Result<Streamed, GitError> {
        // Standard error is not read while streaming, so it goes nowhere
        // rather than into a pipe that could fill.
        let mut child = self.spawn(Stdio::null())?;
        let stdout = child.stdout.take();
        Ok(Streamed {
            command: self.describe(),
            child,
            stdout,
            eof: false,
        })
    }
}

/// A running git whose standard output is being read. Reading it through
/// [`std::io::Read`] notes when the output ended, so [`Streamed::finish`]
/// can tell a complete read from one the caller stopped early.
pub(crate) struct Streamed {
    command: String,
    child: Child,
    stdout: Option<ChildStdout>,
    eof: bool,
}

impl Read for Streamed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some(out) = self.stdout.as_mut() else {
            self.eof = true;
            return Ok(0);
        };
        let n = out.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.eof = true;
        }
        Ok(n)
    }
}

impl Streamed {
    /// Reaps the child. When the caller read to the end of the output, git
    /// must have exited successfully, or what was read may be cut short by a
    /// failure and is refused. When the caller stopped early, the child is
    /// killed and its status does not matter: nothing past the stop is used.
    pub(crate) fn finish(mut self) -> Result<(), GitError> {
        drop(self.stdout.take());
        if !self.eof {
            let _ = self.child.kill();
        }
        let status = self.child.wait().map_err(|source| GitError::Pipe {
            command: self.command.clone(),
            source,
        })?;
        if self.eof && !status.success() {
            return Err(GitError::Failed {
                command: self.command,
                status: status.to_string(),
                stderr: "the output may be incomplete".to_owned(),
            });
        }
        Ok(())
    }
}

/// The exit code in a status as `ExitStatus` displays it (`exit status: 1`).
fn status_code(status: &str) -> Option<i32> {
    status.rsplit(' ').next()?.parse().ok()
}

/// Parses `git version 2.45.1` (also `2.39.3 (Apple Git-146)` and
/// `2.45.1.windows.1`) into major and minor.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let v = text.trim().strip_prefix("git version ")?;
    let mut parts = v.split(|c: char| !c.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// Checks once per program that git is new enough. `Err` holds a message
/// for the user naming the minimum version.
pub(crate) fn check_version(config: &GitConfig) -> Result<(), String> {
    static CHECKED: OnceLock<Mutex<HashMap<PathBuf, Result<(), String>>>> = OnceLock::new();
    let cache = CHECKED.get_or_init(Mutex::default);
    if let Ok(map) = cache.lock()
        && let Some(known) = map.get(&config.program)
    {
        return known.clone();
    }
    let result = probe_version(config);
    // A spawn failure is not cached: git may be installed later.
    let cacheable = !matches!(&result, Err(VersionProblem::Spawn(_)));
    let result = result.map_err(|p| p.message());
    if cacheable && let Ok(mut map) = cache.lock() {
        map.insert(config.program.clone(), result.clone());
    }
    result
}

enum VersionProblem {
    Spawn(String),
    Other(String),
}

impl VersionProblem {
    fn message(self) -> String {
        match self {
            Self::Spawn(m) | Self::Other(m) => m,
        }
    }
}

fn probe_version(config: &GitConfig) -> Result<(), VersionProblem> {
    let (min_major, min_minor) = MIN_GIT_VERSION;
    let cwd = std::env::temp_dir();
    let mut version = Git::new(config, &cwd).arg("--version");
    version.filters = Filters::Skip;
    let text = match version.text() {
        Ok(t) => t,
        Err(e @ GitError::Spawn { .. }) => {
            return Err(VersionProblem::Spawn(format!("git could not be run ({e})")));
        }
        Err(e) => return Err(VersionProblem::Other(e.to_string())),
    };
    match parse_version(&text) {
        Some(v) if v >= MIN_GIT_VERSION => Ok(()),
        Some((major, minor)) => Err(VersionProblem::Other(format!(
            "git {major}.{minor} is too old; agentcode needs git {min_major}.{min_minor} or newer"
        ))),
        None => Err(VersionProblem::Other(format!(
            "could not read the git version from `{text}`; agentcode needs git \
             {min_major}.{min_minor} or newer"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("git version 2.45.1"), Some((2, 45)));
        assert_eq!(
            parse_version("git version 2.39.3 (Apple Git-146)\n"),
            Some((2, 39))
        );
        assert_eq!(parse_version("git version 2.36.0.windows.1"), Some((2, 36)));
        assert_eq!(parse_version("hello"), None);
        assert!((2, 35) < MIN_GIT_VERSION && (3, 0) > MIN_GIT_VERSION);
    }

    #[test]
    fn inherited_git_variables_are_scrubbed() {
        let env = [
            ("GIT_DIR", "/elsewhere"),
            ("GIT_CONFIG_PARAMETERS", "'core.excludesfile'='x'"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_0", "/tmp/hooks"),
            ("GIT_CONFIG_GLOBAL", "/home/u/.gitconfig"),
            ("GIT_CONFIG_SYSTEM", "/etc/gitconfig"),
            ("GIT_CONFIG", "/x"),
            ("HOME", "/home/u"),
            ("PATH", "/usr/bin"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let names = scrubbed_names(env);
        let names: Vec<_> = names.iter().map(|n| n.to_string_lossy()).collect();
        assert_eq!(names.len(), 8, "{names:?}");
        assert!(!names.iter().any(|n| n == "HOME" || n == "PATH"));
    }

    #[test]
    fn global_and_system_files_are_off_and_overridable() {
        let mut config = GitConfig::default();
        let cwd = std::env::temp_dir();
        let get = |cmd: &Command, key: &str| {
            cmd.get_envs()
                .filter(|(k, _)| *k == OsStr::new(key))
                .last()
                .and_then(|(_, v)| v.map(OsStr::to_owned))
        };
        let cmd = Git::new(&config, &cwd).command().unwrap();
        assert_eq!(get(&cmd, "GIT_CONFIG_NOSYSTEM"), Some("1".into()));
        assert_eq!(get(&cmd, "GIT_CONFIG_GLOBAL"), Some(NULL_DEVICE.into()));
        config
            .env
            .push(("GIT_CONFIG_GLOBAL".into(), "/chosen".into()));
        let cmd = Git::new(&config, &cwd).command().unwrap();
        assert_eq!(get(&cmd, "GIT_CONFIG_GLOBAL"), Some("/chosen".into()));
    }
}
