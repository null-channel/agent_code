//! The seam between the driver and the `codex app-server` process.
//!
//! [`Launcher`] starts one app-server and hands back its pipes. The real
//! one, [`ProcessLauncher`], starts the child in a process group of its own
//! and stops the whole group when the guard is dropped; tests
//! plug in a launcher whose "process" is a scripted fake speaking over
//! in-memory pipes.

use std::collections::BTreeMap;
use std::path::Path;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::process::Command;

use crate::{process, program};

/// What to start.
///
/// `Debug` shows the names of the added environment variables, never their
/// values.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LaunchSpec {
    /// The program, found on `PATH` when not a path. With `cwd`, a
    /// relative path is resolved against `cwd`.
    pub program: String,
    /// Its arguments (normally `["app-server"]`).
    pub args: Vec<String>,
    /// Extra environment variables (for example `CODEX_HOME`).
    pub env: BTreeMap<String, String>,
    /// Working directory. The server's when absent.
    pub cwd: Option<String>,
}

impl std::fmt::Debug for LaunchSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .finish()
    }
}

/// A running app-server: its stdin, its stdout, and a guard whose drop
/// stops it.
pub struct Pipes {
    /// Lines to the app-server.
    pub stdin: Box<dyn AsyncWrite + Send + Unpin>,
    /// Lines from the app-server.
    pub stdout: Box<dyn AsyncRead + Send + Unpin>,
    /// Dropping this stops the app-server and its children.
    pub guard: Box<dyn Send + Sync>,
}

impl std::fmt::Debug for Pipes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipes").finish_non_exhaustive()
    }
}

/// Why an app-server could not be started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LaunchError {
    /// The program does not exist.
    #[error("`{0}` was not found")]
    NotFound(String),
    /// Anything else.
    #[error("could not start `{program}`: {message}")]
    Failed {
        /// The program.
        program: String,
        /// The OS error.
        message: String,
    },
}

/// Starts app-servers. One call per session (and per probe).
#[async_trait]
pub trait Launcher: Send + Sync + 'static {
    /// Starts one app-server.
    async fn launch(&self, spec: &LaunchSpec) -> Result<Pipes, LaunchError>;
}

/// Spawns the real `codex app-server` as the leader of a process group of
/// its own. Its stdout ends shortly after it exits,
/// even while a child of it still holds the pipe; dropping the guard stops
/// the whole group. Its stderr is drained into `tracing` at debug level.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessLauncher;

#[async_trait]
impl Launcher for ProcessLauncher {
    async fn launch(&self, spec: &LaunchSpec) -> Result<Pipes, LaunchError> {
        Self::start(&spec.program, command(spec))
    }
}

impl ProcessLauncher {
    /// Start a caller-prepared command with the same pipes, supervision
    /// and process group cleanup as a regular app-server.
    pub fn launch_command(cmd: Command) -> Result<Pipes, LaunchError> {
        let program = cmd.as_std().get_program().to_string_lossy().into_owned();
        Self::start(&program, Ok(cmd))
    }

    fn start(program: &str, cmd: std::io::Result<Command>) -> Result<Pipes, LaunchError> {
        let spawned = cmd.and_then(process::spawn).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => LaunchError::NotFound(program.to_owned()),
            _ => LaunchError::Failed {
                program: program.to_owned(),
                message: e.to_string(),
            },
        })?;
        if let Some(stderr) = spawned.stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "ac_driver_codex::stderr", "{line}");
                }
            });
        }
        Ok(Pipes {
            stdin: Box::new(spawned.stdin),
            stdout: Box::new(spawned.stdout),
            guard: Box::new(spawned.control),
        })
    }
}

/// The command for `spec`. With a working directory, the program is
/// resolved for it explicitly: a relative path against that directory, a
/// bare name on the absolute `PATH` entries only, never against the
/// server's own working directory. Without one, as the OS finds it.
fn command(spec: &LaunchSpec) -> std::io::Result<Command> {
    let mut cmd = match &spec.cwd {
        Some(cwd) => {
            let path = program::path_for(spec.env.iter());
            let resolved = program::resolve(&spec.program, Path::new(cwd), path.as_deref())?;
            let mut cmd = Command::new(resolved);
            cmd.current_dir(cwd);
            cmd
        }
        None => Command::new(&spec.program),
    };
    cmd.args(&spec.args).envs(&spec.env);
    Ok(cmd)
}
