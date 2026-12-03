//! Running the `git` program as a child process.
//!
//! Every invocation clears the environment variables that would redirect git
//! to another repository or index, forces the C locale so messages are
//! stable, never prompts, and takes no optional locks (so read-only commands
//! never rewrite the user's index).

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use crate::error::GitError;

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

/// Variables that would point git somewhere other than `cwd`.
const CLEARED_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_NAMESPACE",
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
    "GIT_EXTERNAL_DIFF",
    "GIT_DIFF_OPTS",
];

/// One git invocation being built.
pub(crate) struct Git<'a> {
    config: &'a GitConfig,
    cwd: &'a Path,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    stdin: Option<Vec<u8>>,
}

impl<'a> Git<'a> {
    pub(crate) fn new(config: &'a GitConfig, cwd: &'a Path) -> Self {
        Self {
            config,
            cwd,
            args: vec!["-c".into(), "core.quotepath=false".into()],
            env: Vec::new(),
            stdin: None,
        }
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
            .skip(2)
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.config.program);
        cmd.current_dir(self.cwd);
        for k in CLEARED_ENV {
            cmd.env_remove(k);
        }
        cmd.env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_PAGER", "cat");
        for (k, v) in &self.config.env {
            cmd.env(k, v);
        }
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        cmd.args(&self.args);
        cmd
    }

    fn spawn(&self, stderr: Stdio) -> Result<Child, GitError> {
        let mut cmd = self.command();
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
        })
    }
}

/// A running git whose standard output is being read.
pub(crate) struct Streamed {
    command: String,
    child: Child,
    stdout: Option<ChildStdout>,
}

impl Streamed {
    pub(crate) fn reader(&mut self) -> Option<&mut ChildStdout> {
        self.stdout.as_mut()
    }

    /// Stops the child (it may not have been read to the end) and reaps it.
    pub(crate) fn finish(mut self) -> Result<(), GitError> {
        drop(self.stdout.take());
        let _ = self.child.kill();
        self.child
            .wait()
            .map(|_| ())
            .map_err(|source| GitError::Pipe {
                command: self.command,
                source,
            })
    }
}
