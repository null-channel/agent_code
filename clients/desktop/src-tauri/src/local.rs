//! The local server: its socket, and starting it when none is running.
//!
//! The rules are the command-line bridge's (`crates/ac-cli/src/remote/autostart.rs`),
//! so the app, the bridge and an editor starting at the same moment start one
//! server between them:
//!
//! 1. Connect to the socket (`$AGENTCODE_SOCKET`, else
//!    `$XDG_RUNTIME_DIR/agentcode/agentcode.sock`). Done if a server answers.
//! 2. Otherwise take the exclusive lock `<socket>.start` (mode 0600), and
//!    connect again: another starter may have finished meanwhile.
//! 3. Start `agentcode serve --detached --socket <socket>`, its output appended
//!    to `server.log` in the data directory, and wait up to 30 seconds for the
//!    socket to accept. A server that exits during start is reported with the
//!    end of its log.
//!
//! Before the first connect of a run, a server that an older version of the
//! program left running with nothing going on in it is stopped, so step 3
//! starts the new one (see `older.rs`).
//!
//! The started server leaves the app's session (`--detached`) and keeps running
//! after the app quits, as it does when the bridge starts it. It is given the
//! environment of the person's login shell (see `shell_env.rs`), so it finds
//! the agents a terminal finds.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use ac_net::{ConnectError, Connection, connect_unix};
use nix::fcntl::{Flock, FlockArg};
use tokio::time::Instant;

use crate::older::{BinaryStopper, OlderServer};
use crate::shell_env::{Resolved, ShellEnv};

/// Overrides the socket path, as for the command-line program.
pub const SOCKET_ENV: &str = "AGENTCODE_SOCKET";

/// Why the local server could not be reached.
#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    /// No server is running and there is no binary to start one.
    #[error("no server is running and the agentcode program was not found")]
    NoBinary,
    /// The socket exists but could not be used (unsafe directory, I/O error).
    #[error("cannot reach the local server: {0}")]
    Unreachable(String),
    /// Taking the start lock failed.
    #[error("cannot take the start lock {path}: {reason}")]
    Lock { path: PathBuf, reason: String },
    /// Starting the server failed, or it exited during start.
    #[error("{0}")]
    Start(String),
    /// The server did not accept connections in time.
    #[error("the local server did not start within {0}s; see {1}")]
    Timeout(u64, PathBuf),
}

/// A server that was started and is being waited for.
pub trait Started: Send {
    /// A description of how it exited, when it has.
    fn exited(&mut self) -> Option<String>;
    /// It is up: stop watching it (and reap it when it exits).
    fn detach(self: Box<Self>);
}

/// Starts a server that will listen on the socket, with the environment
/// `env`.
pub trait Starter: Send + Sync + 'static {
    fn start(&self, env: &Resolved) -> Result<Box<dyn Started>, LocalError>;
}

/// The local server and how to start it.
#[derive(Clone)]
pub struct LocalServer {
    pub socket: PathBuf,
    /// Where a started server writes its output.
    pub log: PathBuf,
    pub starter: Arc<dyn Starter>,
    /// The environment the programs the app starts get: a started server,
    /// and `ssh` (see `target.rs`).
    pub env: ShellEnv,
    pub start_timeout: Duration,
    pub poll: Duration,
    /// A server an older version of the program left running.
    pub older: Arc<OlderServer>,
}

impl std::fmt::Debug for LocalServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalServer")
            .field("socket", &self.socket)
            .field("log", &self.log)
            .finish_non_exhaustive()
    }
}

impl LocalServer {
    /// The usual paths, starting servers with `binary` (none: cannot start).
    pub fn from_env(binary: Option<PathBuf>) -> Self {
        let socket = std::env::var_os(SOCKET_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(ac_net::default_socket_path);
        let log = data_dir().join("server.log");
        Self {
            older: Arc::new(OlderServer::new(Arc::new(BinaryStopper {
                binary: binary.clone(),
                socket: socket.clone(),
            }))),
            starter: Arc::new(BinaryStarter {
                binary,
                socket: socket.clone(),
                log: log.clone(),
            }),
            socket,
            log,
            env: ShellEnv::from_env(),
            start_timeout: Duration::from_secs(30),
            poll: Duration::from_millis(50),
        }
    }

    /// The lock two starters take so only one starts a server.
    pub fn start_lock(&self) -> PathBuf {
        let mut name = self.socket.as_os_str().to_owned();
        name.push(".start");
        PathBuf::from(name)
    }

    /// Connects to the socket, starting a server first when none is running.
    pub async fn connect(&self) -> Result<Connection, LocalError> {
        self.older.replace_once().await;
        match connect_unix(&self.socket).await {
            Ok(c) => return Ok(c),
            Err(ConnectError::NotRunning { .. }) => {}
            Err(e) => return Err(LocalError::Unreachable(e.to_string())),
        }
        // Asked before the lock is taken: it can take seconds, and another
        // program waiting to start a server should not wait for this one's
        // shell.
        let env = self.env.get().await;
        let lock = self.lock().await?;
        let result = self.start_and_wait(&env).await;
        drop(lock);
        result
    }

    async fn lock(&self) -> Result<Flock<File>, LocalError> {
        let path = self.start_lock();
        let fail = |reason: String| LocalError::Lock {
            path: path.clone(),
            reason,
        };
        if let Some(dir) = path.parent() {
            create_private_dir(dir).map_err(|e| fail(e.to_string()))?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .map_err(|e| fail(e.to_string()))?;
        let locked =
            tokio::task::spawn_blocking(move || Flock::lock(file, FlockArg::LockExclusive))
                .await
                .map_err(|e| fail(e.to_string()))?;
        locked.map_err(|(_, errno)| fail(errno.to_string()))
    }

    async fn start_and_wait(&self, env: &Resolved) -> Result<Connection, LocalError> {
        // Someone else may have started one while this waited for the lock.
        if let Ok(c) = connect_unix(&self.socket).await {
            return Ok(c);
        }
        let mut started = self.starter.start(env)?;
        let deadline = Instant::now() + self.start_timeout;
        loop {
            match connect_unix(&self.socket).await {
                Ok(c) => {
                    started.detach();
                    return Ok(c);
                }
                Err(ConnectError::NotRunning { .. }) => {}
                Err(e) => return Err(LocalError::Unreachable(e.to_string())),
            }
            if let Some(how) = started.exited() {
                return Err(LocalError::Start(format!(
                    "the server exited during start ({how}); see {}{}",
                    self.log.display(),
                    log_tail(&self.log)
                )));
            }
            if Instant::now() >= deadline {
                return Err(LocalError::Timeout(
                    self.start_timeout.as_secs(),
                    self.log.clone(),
                ));
            }
            tokio::time::sleep(self.poll).await;
        }
    }
}

/// `$XDG_DATA_HOME/agentcode` (absolute values only), else
/// `~/.local/share/agentcode`: the server's default data directory.
pub fn data_dir() -> PathBuf {
    let xdg = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let base = xdg.unwrap_or_else(|| {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(".local/share")
    });
    base.join("agentcode")
}

/// Starts `agentcode serve --detached --socket <socket>`.
struct BinaryStarter {
    binary: Option<PathBuf>,
    socket: PathBuf,
    log: PathBuf,
}

impl Starter for BinaryStarter {
    fn start(&self, env: &Resolved) -> Result<Box<dyn Started>, LocalError> {
        let Some(binary) = &self.binary else {
            return Err(LocalError::NoBinary);
        };
        let open_log = || -> std::io::Result<File> {
            if let Some(dir) = self.log.parent() {
                create_private_dir(dir)?;
            }
            OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&self.log)
        };
        let mut out = open_log()
            .map_err(|e| LocalError::Start(format!("cannot open {}: {e}", self.log.display())))?;
        if let Resolved::Own { why: Some(why) } = env {
            // Agents may then be reported as not installed that a terminal
            // finds: say why where the server's own messages are.
            let _ = writeln!(
                out,
                "agentcode desktop: starting the server with the app's own environment, not \
                 your login shell's: {why}"
            );
        }
        let err = out
            .try_clone()
            .map_err(|e| LocalError::Start(e.to_string()))?;
        let mut cmd = tokio::process::Command::new(binary);
        cmd.arg("serve")
            .arg("--detached")
            .arg("--socket")
            .arg(&self.socket)
            .stdin(Stdio::null())
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            .kill_on_drop(false);
        env.apply(&mut cmd);
        let child = cmd
            .spawn()
            .map_err(|e| LocalError::Start(format!("cannot start {}: {e}", binary.display())))?;
        Ok(Box::new(ChildStarted(child)))
    }
}

struct ChildStarted(tokio::process::Child);

impl Started for ChildStarted {
    fn exited(&mut self) -> Option<String> {
        match self.0.try_wait() {
            Ok(Some(status)) => Some(status.to_string()),
            Ok(None) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    fn detach(self: Box<Self>) {
        let mut child = self.0;
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
    }
}

/// Creates a directory and its parents with mode 0700.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// The last lines of the log, for an error message.
fn log_tail(log: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(log) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().rev().take(5).collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut s = String::from(":\n");
    for l in lines.into_iter().rev() {
        s.push_str("  ");
        s.push_str(l);
        s.push('\n');
    }
    s.trim_end().to_owned()
}

#[cfg(test)]
mod tests;
