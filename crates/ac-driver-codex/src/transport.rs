//! The seam between the driver and the `codex app-server` process.
//!
//! [`Launcher`] starts one app-server and hands back its pipes. The real
//! one, [`ProcessLauncher`], spawns the child with `kill_on_drop`; tests
//! plug in a launcher whose "process" is a scripted fake speaking over
//! in-memory pipes.

use std::collections::BTreeMap;
use std::process::Stdio;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::process::{Child, Command};

/// What to start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchSpec {
    /// The program, found on `PATH` when not a path.
    pub program: String,
    /// Its arguments (normally `["app-server"]`).
    pub args: Vec<String>,
    /// Extra environment variables (for example `CODEX_HOME`).
    pub env: BTreeMap<String, String>,
    /// Working directory. The server's when absent.
    pub cwd: Option<String>,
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

/// Spawns the real `codex app-server`. Its stderr is drained into
/// `tracing` at debug level.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessLauncher;

struct ChildGuard(#[allow(dead_code, reason = "held for kill_on_drop")] Child);

#[async_trait]
impl Launcher for ProcessLauncher {
    async fn launch(&self, spec: &LaunchSpec) -> Result<Pipes, LaunchError> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .envs(&spec.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => LaunchError::NotFound(spec.program.clone()),
            _ => LaunchError::Failed {
                program: spec.program.clone(),
                message: e.to_string(),
            },
        })?;
        let fail = |what: &str| LaunchError::Failed {
            program: spec.program.clone(),
            message: format!("no {what} pipe"),
        };
        let stdin = child.stdin.take().ok_or_else(|| fail("stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| fail("stdout"))?;
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "ac_driver_codex::stderr", "{line}");
                }
            });
        }
        Ok(Pipes {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            guard: Box::new(ChildGuard(child)),
        })
    }
}
