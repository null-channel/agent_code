//! The environment of the person's login shell, for the programs the app
//! starts.
//!
//! An app started from a launcher gets the desktop session's environment,
//! not a terminal's: `PATH` lacks what the shell's startup files add
//! (`~/.local/bin`, a Node version manager) and variables set there (an ssh
//! agent's socket, an API key) are missing. A server started that way does
//! not find `codex`, `claude` or `node`, and reports agents as not installed
//! that work in a terminal. So before the app starts the local server or
//! `ssh`, it asks the login shell for its environment, once, and starts them
//! with that: the same environment a server started from a terminal has.
//!
//! The shell is `$SHELL`, else the one in the password database. It is run
//! as a login and interactive shell, in a session of its own (so it has no
//! terminal to wait for), with `AGENTCODE_RESOLVING_ENVIRONMENT=1` set so a
//! startup file can tell, and it has ten seconds. When it fails, takes
//! longer, is a shell this module does not know how to ask, or
//! `AGENTCODE_SHELL_ENV=0` is set, programs get the app's own environment
//! and the reason is kept for the server log.
//!
//! The answer is kept for as long as the app runs. A shell that did not
//! answer (a loaded machine at login, a prompt nobody answered) is asked
//! once more the next time a program is started, and then no more.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop, ProcessSession};
use tokio::io::AsyncReadExt;
use tokio::sync::OnceCell;

/// An environment: names and values, as a child process is given them.
pub type EnvVars = Vec<(OsString, OsString)>;

/// Set to `0` to start programs with the app's own environment.
pub const SWITCH_ENV: &str = "AGENTCODE_SHELL_ENV";

/// Set to `1` in the shell that is asked, so a startup file can tell it is
/// not a terminal's (and skip, say, starting a terminal multiplexer).
pub const RESOLVING_ENV: &str = "AGENTCODE_RESOLVING_ENVIRONMENT";

/// How long the shell has to answer.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// How many times a shell that does not answer is asked before the app's own
/// environment is settled on.
const ATTEMPTS: u32 = 2;

/// How long a shell that has answered has to exit before it, and what it
/// left running, is stopped.
const EXIT_GRACE: Duration = Duration::from_millis(500);

/// The most output read from the shell (startup files may print before the
/// environment does).
const MAX_OUTPUT: usize = 4 * 1024 * 1024;

/// Variables that describe the one shell that was asked, not the person's
/// environment.
const SHELL_OWN: &[&str] = &["_", "SHLVL", "PWD", "OLDPWD", RESOLVING_ENV];

/// Why the login shell's environment could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ShellEnvError {
    #[error("no login shell is known ($SHELL is not set and the password database names none)")]
    NoShell,
    #[error("{0} is not a shell this app knows how to ask")]
    UnknownShell(PathBuf),
    #[error("cannot run {shell}: {reason}")]
    Run { shell: PathBuf, reason: String },
    #[error("{shell} did not answer within {secs}s")]
    Timeout { shell: PathBuf, secs: u64 },
    #[error("{0} did not print its environment")]
    NoAnswer(PathBuf),
    #[error("the environment {0} printed has no PATH")]
    NoPath(PathBuf),
}

/// The environment to start programs with.
#[derive(Debug, Clone)]
pub enum Resolved {
    /// The login shell's.
    Shell(Arc<EnvVars>),
    /// The app's own: `why` says what went wrong, when something did.
    Own { why: Option<Arc<str>> },
}

impl Resolved {
    /// The variables to give a child in place of the app's, if any.
    pub fn vars(&self) -> Option<&EnvVars> {
        match self {
            Self::Shell(vars) => Some(vars),
            Self::Own { .. } => None,
        }
    }

    /// Gives `command` this environment (the app's own is left as it is).
    pub fn apply(&self, command: &mut tokio::process::Command) {
        if let Some(vars) = self.vars() {
            command
                .env_clear()
                .envs(vars.iter().map(|(k, v)| (k.as_os_str(), v.as_os_str())));
        }
    }
}

/// Where the environment comes from.
#[derive(Debug, Clone)]
enum Source {
    Own,
    Shell {
        shell: Option<PathBuf>,
        timeout: Duration,
    },
}

/// The login shell's environment, read at most once and only when a program
/// is about to be started.
#[derive(Debug, Clone)]
pub struct ShellEnv {
    source: Source,
    cell: Arc<OnceCell<Resolved>>,
    /// How many times the shell was asked and did not answer.
    failures: Arc<AtomicU32>,
}

impl ShellEnv {
    /// Always the app's own environment.
    pub fn own() -> Self {
        Self {
            source: Source::Own,
            cell: Arc::default(),
            failures: Arc::default(),
        }
    }

    /// The environment of `shell`, which has `timeout` to answer.
    pub fn of_shell(shell: PathBuf, timeout: Duration) -> Self {
        Self {
            source: Source::Shell {
                shell: Some(shell),
                timeout,
            },
            cell: Arc::default(),
            failures: Arc::default(),
        }
    }

    /// The login shell's environment, unless `AGENTCODE_SHELL_ENV=0`.
    pub fn from_env() -> Self {
        Self::configured(std::env::var_os(SWITCH_ENV).as_deref(), login_shell())
    }

    /// As [`Self::from_env`], given the switch's value and the login shell.
    fn configured(switch: Option<&OsStr>, shell: Option<PathBuf>) -> Self {
        if switch.is_some_and(|v| v == "0") {
            return Self::own();
        }
        Self {
            source: Source::Shell {
                shell,
                timeout: TIMEOUT,
            },
            cell: Arc::default(),
            failures: Arc::default(),
        }
    }

    /// The environment, asking the shell when it has not answered yet.
    pub async fn get(&self) -> Resolved {
        let asked = self
            .cell
            .get_or_try_init(|| async {
                let (shell, timeout) = match &self.source {
                    Source::Own => return Ok(Resolved::Own { why: None }),
                    Source::Shell { shell, timeout } => (shell, *timeout),
                };
                let result = match shell {
                    Some(shell) => resolve(shell, timeout).await,
                    None => Err(ShellEnvError::NoShell),
                };
                let error = match result {
                    Ok(vars) => return Ok(Resolved::Shell(Arc::new(vars))),
                    Err(error) => error,
                };
                tracing::warn!(%error, "using the app's own environment");
                let own = Resolved::Own {
                    why: Some(error.to_string().into()),
                };
                // No shell, or one that cannot be asked, is the same next
                // time. Anything else may have been a slow start: the answer
                // is not kept, so the shell is asked again, up to a limit.
                let settled = matches!(
                    error,
                    ShellEnvError::NoShell | ShellEnvError::UnknownShell(_)
                ) || self.failures.fetch_add(1, Ordering::SeqCst) + 1 >= ATTEMPTS;
                if settled { Ok(own) } else { Err(own) }
            })
            .await;
        match asked {
            Ok(kept) => kept.clone(),
            Err(this_time) => this_time,
        }
    }
}

/// `$SHELL` when it is an absolute path, else the shell the password
/// database gives this user.
fn login_shell() -> Option<PathBuf> {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            nix::unistd::User::from_uid(nix::unistd::Uid::current())
                .ok()
                .flatten()
                .map(|u| u.shell)
                .filter(|p| p.is_absolute())
        })
}

/// The options that make `shell` read the startup files a terminal's shell
/// reads, for the shells whose command syntax the question is written in.
fn flags_for(shell: &Path) -> Option<&'static [&'static str]> {
    match shell.file_name()?.to_str()? {
        // Interactive too: PATH is often set in `.zshrc` or `.bashrc`.
        "zsh" | "bash" | "fish" | "ksh" | "mksh" => Some(&["-l", "-i"]),
        "sh" | "dash" | "ash" => Some(&["-l"]),
        _ => None,
    }
}

/// A string no startup file prints by accident, to find the answer between.
fn marker() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("__agentcode_env_{}_{nanos}__", std::process::id())
}

/// Asks `shell` for its environment.
pub async fn resolve(shell: &Path, timeout: Duration) -> Result<EnvVars, ShellEnvError> {
    let flags = flags_for(shell).ok_or_else(|| ShellEnvError::UnknownShell(shell.to_owned()))?;
    let marker = marker();
    // `command env` is the program, not an alias or function of that name;
    // `-0` ends each variable with a NUL, so values may hold newlines.
    let script = format!("printf '%s' '{marker}'; command env -0; printf '%s' '{marker}'");
    let run = |reason: String| ShellEnvError::Run {
        shell: shell.to_owned(),
        reason,
    };
    let mut command = CommandWrap::with_new(shell, |c| {
        c.args(flags)
            .arg("-c")
            .arg(&script)
            .env(RESOLVING_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
    });
    // A session of its own: an interactive shell that finds a terminal it is
    // not in the foreground of stops and waits for it. The shell leads the
    // session's process group, which is what gets stopped: the shell and
    // what its startup files left running in the background.
    command.wrap(ProcessSession);
    command.wrap(KillOnDrop);
    let mut child = command.spawn().map_err(|e| run(e.to_string()))?;
    let Some(mut stdout) = child.stdout().take() else {
        return Err(run("its output is not readable".to_owned()));
    };
    let answer = tokio::time::timeout(timeout, read_answer(&mut stdout, marker.as_bytes())).await;
    drop(stdout);
    let result = match answer {
        Ok(Ok(out)) => {
            parse(&out, marker.as_bytes()).ok_or_else(|| ShellEnvError::NoAnswer(shell.to_owned()))
        }
        Ok(Err(e)) => Err(run(e.to_string())),
        Err(_) => Err(ShellEnvError::Timeout {
            shell: shell.to_owned(),
            secs: timeout.as_secs(),
        }),
    };
    // A shell that answered may finish by itself; one that did not is
    // stopped at once.
    stop_after(
        child,
        if result.is_ok() {
            EXIT_GRACE
        } else {
            Duration::ZERO
        },
    );
    let vars = result?;
    let has_path = vars
        .iter()
        .any(|(k, v)| k.as_os_str() == "PATH" && !v.is_empty());
    if !has_path {
        return Err(ShellEnvError::NoPath(shell.to_owned()));
    }
    Ok(vars)
}

/// Stops the shell's process group after `grace`, in the background: the
/// shell if it is still there, and anything a startup file left running in
/// it, which would otherwise outlive the question (a terminal's shell takes
/// such things with it when the terminal closes). A program that made a
/// session of its own (a daemon) is not in the group and stays.
fn stop_after(mut child: Box<dyn ChildWrapper>, grace: Duration) {
    tokio::spawn(async move {
        // Not waited for meanwhile: until the shell is reaped its process
        // group's id cannot pass to another group, so the signal below
        // reaches this group or nothing.
        tokio::time::sleep(grace).await;
        let _ = child.start_kill();
        let _ = child.wait().await;
    });
}

/// Reads until the marker has been seen twice (the answer is complete, even
/// if something keeps the pipe open), the output ends or it is too long.
async fn read_answer(
    stdout: &mut tokio::process::ChildStdout,
    marker: &[u8],
) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let n = stdout.read(&mut chunk).await?;
        if n == 0 || out.len() + n > MAX_OUTPUT {
            return Ok(out);
        }
        out.extend_from_slice(&chunk[..n]);
        if between(&out, marker).is_some() {
            return Ok(out);
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// What `out` holds between the first two markers.
fn between<'a>(out: &'a [u8], marker: &[u8]) -> Option<&'a [u8]> {
    let start = find(out, marker)? + marker.len();
    let len = find(&out[start..], marker)?;
    Some(&out[start..start + len])
}

/// The variables printed between the markers, without the shell's own.
fn parse(out: &[u8], marker: &[u8]) -> Option<EnvVars> {
    let mut vars = Vec::new();
    for entry in between(out, marker)?.split(|b| *b == 0) {
        let Some(eq) = entry.iter().position(|b| *b == b'=') else {
            continue;
        };
        let (name, value) = (OsStr::from_bytes(&entry[..eq]), &entry[eq + 1..]);
        if name.is_empty() || SHELL_OWN.iter().any(|own| name == OsStr::new(own)) {
            continue;
        }
        vars.push((name.to_owned(), OsString::from_vec(value.to_vec())));
    }
    Some(vars)
}

#[cfg(test)]
mod tests;
