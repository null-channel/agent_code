//! Running `git` and `gh` as the user would, for the operations that may
//! reach the network: no terminal and no prompts, a time limit, and the
//! whole process group stopped when it runs out.
//!
//! Unlike the commands in `git.rs`, these run with the user's own git
//! configuration (global and system files included): a clone, fetch or
//! push needs the user's credential helpers, SSH settings, `insteadOf`
//! rewrites, identity and filters (Git LFS) to do what the user's own
//! `git` would. The repository's hooks run as they would for the user. What
//! is taken away is every way to ask a person something:
//!
//! - standard input is closed, and the program gets its own process group;
//! - `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, and askpass off
//!   (`GIT_ASKPASS` and `core.askPass` empty, `SSH_ASKPASS` removed);
//! - `GIT_SSH_COMMAND=ssh -o BatchMode=yes` unless the user chose an SSH
//!   command (`GIT_SSH_COMMAND` or `GIT_SSH` in the environment, or
//!   `core.sshCommand`), so a password or host-key question fails;
//! - editors are `:` and pagers `cat`; `gh` gets `GH_PROMPT_DISABLED=1`.
//!
//! Inherited variables that would point git at another repository
//! (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, ...) or pass it
//! configuration on the side (`GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`)
//! are removed. The time limit is wall-clock time, measured here, so a
//! paused async clock does not end a command early.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::git::GitConfig;
use crate::remote_error::RemoteError;
use crate::remote_url::scrub;

/// Standard output kept from one command.
const MAX_STDOUT: usize = 4 * 1024 * 1024;
/// Standard error kept from one command: its end.
const MAX_STDERR: usize = 64 * 1024;
/// The end of the output an error shows.
const TAIL_LINES: usize = 12;
const TAIL_BYTES: usize = 2000;
/// How long to wait for the output to end after the program exited (a
/// process it left behind may hold the pipes open).
const READ_GRACE: Duration = Duration::from_secs(2);

/// Inherited variables removed before running git or `gh`.
const REMOVED: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_QUARANTINE_PATH",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG",
    "GIT_EXTERNAL_DIFF",
    "GIT_TRACE",
    "GIT_TRACE_PACKET",
    "GIT_TRACE_CURL",
    "GIT_CURL_VERBOSE",
    "SSH_ASKPASS",
];

/// Variables set for every run.
const SET: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("GIT_ASKPASS", ""),
    ("GIT_EDITOR", ":"),
    ("GIT_SEQUENCE_EDITOR", ":"),
    ("GIT_MERGE_AUTOEDIT", "no"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("LC_ALL", "C"),
    ("LANGUAGE", "C"),
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
    ("GH_SPINNER_DISABLED", "1"),
    ("GH_PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
];

/// The SSH command used when the user chose none.
pub(crate) const BATCH_SSH: &str = "ssh -o BatchMode=yes";

/// One run of a program.
pub(crate) struct Run<'a> {
    pub program: &'a OsStr,
    pub cwd: &'a Path,
    pub args: Vec<OsString>,
    /// Extra variables, set after the defaults.
    pub env: Vec<(OsString, OsString)>,
    pub limit: Duration,
    /// The command for messages: `git clone`, `gh repo create`.
    pub what: String,
    /// Strings scrubbed from everything kept (see `remote_url::scrub`).
    pub secrets: &'a [String],
}

/// What a finished run printed.
#[derive(Debug)]
pub(crate) struct Ran {
    pub success: bool,
    pub stdout: String,
    /// The end of standard error (or of standard output when standard
    /// error is empty), credentials removed.
    pub tail: String,
}

impl Ran {
    /// `Ok(stdout)`, or [`RemoteError::Failed`] with the tail.
    pub(crate) fn ok(self, what: &str) -> Result<String, RemoteError> {
        if self.success {
            Ok(self.stdout)
        } else {
            Err(RemoteError::Failed {
                what: what.to_owned(),
                detail: self.tail,
            })
        }
    }
}

/// The environment of a git run: the defaults, then the caller's
/// [`GitConfig::env`].
pub(crate) fn git_env(config: &GitConfig, extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = extra
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
    env.extend(config.env.iter().cloned());
    env
}

/// True when the environment the program will see names an SSH command.
pub(crate) fn ssh_chosen_in_env(config: &GitConfig) -> bool {
    let named = |k: &str| {
        config
            .env
            .iter()
            .rev()
            .find(|(n, _)| n == k)
            .map(|(_, v)| !v.is_empty())
            .or_else(|| std::env::var_os(k).map(|v| !v.is_empty()))
            .unwrap_or(false)
    };
    named("GIT_SSH_COMMAND") || named("GIT_SSH")
}

fn reader<R: Read + Send + 'static>(
    mut pipe: R,
    buf: Arc<Mutex<Vec<u8>>>,
    keep_end: bool,
    cap: usize,
) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut b = buf.lock().unwrap_or_else(PoisonError::into_inner);
                    if keep_end {
                        b.extend_from_slice(&chunk[..n]);
                        if b.len() > cap {
                            let cut = b.len() - cap;
                            b.drain(..cut);
                        }
                    } else if b.len() < cap {
                        let room = cap - b.len();
                        b.extend_from_slice(&chunk[..n.min(room)]);
                    }
                }
            }
        }
        let _ = tx.send(());
    });
    rx
}

/// Stops the child's whole process group.
fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;
        if let Ok(pid) = i32::try_from(child.id()) {
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// The last lines of `text`, at most [`TAIL_BYTES`] of them.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(TAIL_LINES);
    let mut out = lines[start..].join("\n");
    if out.len() > TAIL_BYTES {
        let mut cut = out.len() - TAIL_BYTES;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out = out[cut..].to_owned();
    }
    out
}

/// Runs a program to its end or its time limit. `Err` when it could not be
/// started or ran out of time; a non-zero exit is `Ok` with `success`
/// false.
pub(crate) fn run(r: Run<'_>) -> Result<Ran, RemoteError> {
    let mut cmd = Command::new(r.program);
    cmd.current_dir(r.cwd)
        .args(&r.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in REMOVED {
        cmd.env_remove(k);
    }
    for (k, v) in SET {
        cmd.env(k, v);
    }
    for (k, v) in &r.env {
        cmd.env(k, v);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|source| RemoteError::Spawn {
        program: PathBuf::from(r.program).display().to_string(),
        source,
    })?;
    let out = Arc::new(Mutex::new(Vec::new()));
    let err = Arc::new(Mutex::new(Vec::new()));
    let mut done = Vec::new();
    if let Some(p) = child.stdout.take() {
        done.push(reader(p, out.clone(), false, MAX_STDOUT));
    }
    if let Some(p) = child.stderr.take() {
        done.push(reader(p, err.clone(), true, MAX_STDERR));
    }
    let deadline = Instant::now() + r.limit;
    let mut pause = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {}
            Err(e) => {
                kill_group(&mut child);
                let _ = child.wait();
                return Err(RemoteError::io(format!("waiting for `{}`", r.what), e));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            kill_group(&mut child);
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(pause.min(deadline - now));
        pause = (pause * 2).min(Duration::from_millis(25));
    };
    let grace = Instant::now() + READ_GRACE;
    for rx in done {
        let left = grace.saturating_duration_since(Instant::now());
        let _ = rx.recv_timeout(left);
    }
    let take = |b: &Arc<Mutex<Vec<u8>>>| {
        let bytes = std::mem::take(&mut *b.lock().unwrap_or_else(PoisonError::into_inner));
        scrub(&String::from_utf8_lossy(&bytes), r.secrets)
    };
    let stdout = take(&out);
    let stderr = take(&err);
    let t = if stderr.trim().is_empty() {
        tail(&stdout)
    } else {
        tail(&stderr)
    };
    match status {
        Some(s) => Ok(Ran {
            success: s.success(),
            stdout,
            tail: t,
        }),
        None => Err(RemoteError::TimedOut {
            what: r.what,
            limit: r.limit,
            detail: t,
        }),
    }
}

/// A program named by `name`: a path when it holds a `/`, else looked up
/// on `PATH`. `None` when there is no such executable file.
pub fn find_program(name: &Path) -> Option<PathBuf> {
    if name.as_os_str().is_empty() {
        return None;
    }
    if name.components().count() > 1 || name.is_absolute() {
        return is_executable(name).then(|| name.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_last_lines() {
        let text: String = (0..30).map(|i| format!("line {i}\n")).collect();
        let t = tail(&text);
        assert!(t.starts_with("line 18"), "{t}");
        assert!(t.ends_with("line 29"));
    }
}
