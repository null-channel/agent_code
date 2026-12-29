//! Starting an agent: [`AgentConnector`] and the default
//! [`ProcessConnector`], which spawns the configured command.

use std::io::ErrorKind;
use std::path::Path;

use ac_protocol::driver::DriverError;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::Command;

use crate::process::{self, Control};
use crate::program;
use crate::settings::AcpSettings;
use crate::shown;

/// What to start: the settings and the directory to start it in.
#[derive(Debug, Clone)]
pub struct Launch {
    /// The agent's settings (command, environment).
    pub settings: AcpSettings,
    /// The absolute working directory: the session's workspace, or for a
    /// probe the directory the server names (else the server's own). A
    /// relative program path is resolved against it.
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

/// Spawns the configured command with piped stdio in the launch's working
/// directory, as the leader of a process group of its own. Killing or
/// dropping its handle stops the whole group (`SIGTERM`, then `SIGKILL`
/// after a grace period), so nothing the agent started is left behind. Its
/// output ends shortly after it exits, even while something it started
/// still holds the pipe, so its death is always noticed.
///
/// A relative program path is resolved against that directory and a bare
/// name on the absolute entries of `PATH` (the agent's `env` may set it),
/// never against the server's own working directory.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessConnector;

struct ProcessHandle {
    control: Control,
}

impl AgentHandle for ProcessHandle {
    fn kill(&self) {
        self.control.stop();
    }

    fn exit_status(&self) -> Option<String> {
        self.control.exit_status()
    }
}

impl AgentConnector for ProcessConnector {
    fn connect(&self, launch: &Launch) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError> {
        let Some((program, args)) = launch.settings.command.split_first() else {
            return Err(DriverError::InvalidParams {
                message: "an ACP agent needs `command`".into(),
            });
        };
        let path = program::path_for(launch.settings.env.iter());
        let resolved = program::resolve(program, Path::new(&launch.cwd), path.as_deref());
        let spawned = resolved.and_then(|resolved| {
            let mut cmd = Command::new(resolved);
            cmd.args(args)
                .envs(&launch.settings.env)
                .current_dir(&launch.cwd);
            process::spawn(cmd)
        });
        Self::finish(program, spawned)
    }
}

impl ProcessConnector {
    /// Start a caller-prepared command with the same pipes and process
    /// group cleanup as an ordinary ACP agent.
    pub fn connect_command(cmd: Command) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError> {
        let program = cmd.as_std().get_program().to_string_lossy().into_owned();
        Self::finish(&program, process::spawn(cmd))
    }

    fn finish(
        program: &str,
        spawned: std::io::Result<process::Spawned>,
    ) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError> {
        let spawned = spawned.map_err(|e| {
            // From the agent's settings: shown bounded.
            let program = shown::command(program);
            match e.kind() {
                ErrorKind::NotFound => DriverError::NotInstalled {
                    message: format!(
                        "`{program}` was not found; install the agent or fix `command`"
                    ),
                },
                _ => DriverError::Crashed {
                    message: format!("could not start `{program}`: {e}"),
                },
            }
        })?;
        let stderr = spawned
            .stderr
            .map(|s| Box::new(s) as Box<dyn AsyncRead + Send + Unpin>);
        let io = AgentIo {
            writer: Box::new(spawned.stdin),
            reader: Box::new(spawned.stdout),
            stderr,
        };
        let handle = ProcessHandle {
            control: spawned.control,
        };
        Ok((io, Box::new(handle)))
    }
}
