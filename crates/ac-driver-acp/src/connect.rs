//! Starting an agent: [`AgentConnector`] and the default
//! [`ProcessConnector`], which spawns the configured command.

use std::io::ErrorKind;
use std::sync::{Arc, Mutex, PoisonError};

use ac_protocol::driver::DriverError;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::{Child, Command};

use crate::settings::AcpSettings;

/// What to start: the settings and the directory to start it in.
#[derive(Debug, Clone)]
pub struct Launch {
    /// The agent's settings (command, environment).
    pub settings: AcpSettings,
    /// The absolute working directory (the session's workspace).
    pub cwd: String,
}

/// A connected agent's byte streams.
pub struct AgentIo {
    /// The agent's input (its stdin).
    pub writer: Box<dyn AsyncWrite + Send + Unpin>,
    /// The agent's output (its stdout): newline-delimited JSON-RPC.
    pub reader: Box<dyn AsyncRead + Send + Unpin>,
    /// The agent's diagnostics (its stderr), when there is one.
    pub stderr: Option<Box<dyn AsyncRead + Send + Unpin>>,
}

impl std::fmt::Debug for AgentIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentIo").finish_non_exhaustive()
    }
}

/// Something the connection can stop: the agent process, or a test agent.
pub trait AgentHandle: Send + Sync {
    /// Stops the agent at once. Idempotent.
    fn kill(&self);
    /// A short description of how the agent ended, once it has (for
    /// example `exit status: 3`). `None` while it runs or when unknown.
    fn exit_status(&self) -> Option<String>;
}

/// Starts agents. The driver uses [`ProcessConnector`] unless built with
/// another one (tests use an in-process fake agent).
pub trait AgentConnector: Send + Sync {
    /// Starts one agent and returns its streams and a handle to stop it.
    /// Errors: [`DriverError::NotInstalled`] when the command does not
    /// exist, [`DriverError::Crashed`] when it cannot be started.
    fn connect(&self, launch: &Launch) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError>;
}

/// Spawns the configured command with piped stdio in the session's working
/// directory. The child is killed when its handle is dropped or killed.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessConnector;

struct ProcessHandle {
    child: Arc<Mutex<Child>>,
}

impl AgentHandle for ProcessHandle {
    fn kill(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = child.start_kill();
    }

    fn exit_status(&self) -> Option<String> {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        match child.try_wait() {
            Ok(Some(status)) => Some(status.to_string()),
            _ => None,
        }
    }
}

impl AgentConnector for ProcessConnector {
    fn connect(&self, launch: &Launch) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError> {
        let Some((program, args)) = launch.settings.command.split_first() else {
            return Err(DriverError::InvalidParams {
                message: "an ACP agent needs `command`".into(),
            });
        };
        let mut cmd = Command::new(program);
        cmd.args(args)
            .envs(&launch.settings.env)
            .current_dir(&launch.cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            ErrorKind::NotFound => DriverError::NotInstalled {
                message: format!("`{program}` was not found; install the agent or fix `command`"),
            },
            _ => DriverError::Crashed {
                message: format!("could not start `{program}`: {e}"),
            },
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.start_kill();
            return Err(DriverError::Crashed {
                message: "the agent's stdio could not be captured".into(),
            });
        };
        let stderr = child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn AsyncRead + Send + Unpin>);
        let io = AgentIo {
            writer: Box::new(stdin),
            reader: Box::new(stdout),
            stderr,
        };
        let handle = ProcessHandle {
            child: Arc::new(Mutex::new(child)),
        };
        Ok((io, Box::new(handle)))
    }
}
