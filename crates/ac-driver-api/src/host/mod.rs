//! Services the server offers a driver: [`DriverHost`].
//!
//! Some harnesses delegate file and terminal access to their client (ACP
//! agents call `fs/*` and `terminal/*`). A driver for such a harness
//! forwards those calls to the [`DriverHost`] it got at
//! [`crate::Driver::open`]. The server implements the trait for each
//! session, scoped to the session's workspace and subject to its policies.
//!
//! Two implementations live here: [`LocalHost`], backed by the real
//! filesystem and real child processes and rooted at a directory (for tests,
//! the mock driver and simple embeddings), and [`NullHost`], which refuses
//! everything.
//!
//! Paths given to a host are absolute or relative to the workspace root and
//! must resolve inside it; anything else is [`HostError::OutsideWorkspace`].

mod local;
mod terminal;

use std::collections::BTreeMap;

use ac_protocol::driver::DriverError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub use local::LocalHost;

/// The services a driver may use for one session. Implemented by the
/// server; every method is safe to call concurrently.
#[async_trait]
pub trait DriverHost: Send + Sync {
    /// Reads a text file inside the workspace. `line` is the 1-based first
    /// line to return (the whole file when absent); `limit` is the most lines
    /// to return (all when absent). Lines keep their line endings.
    async fn read_text_file(
        &self,
        path: &str,
        line: Option<u32>,
        limit: Option<u32>,
    ) -> Result<String, HostError>;

    /// Writes a text file inside the workspace, replacing its content and
    /// creating it, and any missing parent directories, if needed.
    async fn write_text_file(&self, path: &str, content: &str) -> Result<(), HostError>;

    /// Starts a command and returns its terminal id. Output (stdout and
    /// stderr combined) is captured until the terminal is released.
    async fn create_terminal(&self, spec: TerminalSpec) -> Result<TerminalId, HostError>;

    /// The output captured so far and, once the command exited, its exit
    /// status. Does not wait.
    async fn terminal_output(&self, id: &TerminalId) -> Result<TerminalOutput, HostError>;

    /// Waits for the command to exit and returns its exit status. Returns at
    /// once if it already has.
    async fn wait_for_terminal_exit(&self, id: &TerminalId) -> Result<TerminalExit, HostError>;

    /// Kills the command. The terminal stays valid: its output and exit
    /// status can still be read. Killing a command that already exited is
    /// `Ok`.
    async fn kill_terminal(&self, id: &TerminalId) -> Result<(), HostError>;

    /// Kills the command if it still runs and frees the terminal. The id is
    /// invalid afterwards. Every terminal a driver creates must be released.
    async fn release_terminal(&self, id: &TerminalId) -> Result<(), HostError>;
}

/// What command to run in a terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSpec {
    /// The program, found on `PATH` when not a path.
    pub command: String,
    /// Its arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra environment variables, added to the host's environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Working directory, absolute or relative to the workspace root; inside
    /// the workspace. The workspace root when absent.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Keep at most this many bytes of output, dropping from the start (at a
    /// character boundary). Unlimited when absent.
    #[serde(default)]
    pub output_byte_limit: Option<u64>,
}

/// A terminal's id, chosen by the host.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TerminalId(pub String);

impl std::fmt::Display for TerminalId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A terminal's output so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalOutput {
    /// Combined stdout and stderr, decoded as UTF-8 (invalid bytes
    /// replaced).
    pub output: String,
    /// True when output was dropped to stay under the byte limit.
    pub truncated: bool,
    /// The exit status, once the command exited. Absent while it runs.
    pub exit: Option<TerminalExit>,
}

/// How a command ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalExit {
    /// The exit code. Absent when a signal ended it.
    pub exit_code: Option<i32>,
    /// The signal that ended it, for example `SIGKILL`. Absent otherwise.
    pub signal: Option<String>,
}

/// Why a host call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    /// The host does not offer this service, or its policy refused the call.
    #[error("refused: {message}")]
    Refused {
        /// Why.
        message: String,
    },
    /// The path resolves outside the session's workspace.
    #[error("outside the workspace: {path}")]
    OutsideWorkspace {
        /// The path as given.
        path: String,
    },
    /// The file does not exist.
    #[error("not found: {path}")]
    NotFound {
        /// The path as given.
        path: String,
    },
    /// No terminal with this id (never created, or released).
    #[error("unknown terminal: {id}")]
    UnknownTerminal {
        /// The id as given.
        id: String,
    },
    /// Any other I/O failure, including a command that could not start.
    #[error("i/o error: {message}")]
    Io {
        /// What failed.
        message: String,
    },
}

impl From<HostError> for DriverError {
    /// Maps a host failure to the driver error a driver returns when it
    /// cannot proceed: `NotFound` and `UnknownTerminal` become `NotFound`,
    /// `OutsideWorkspace` becomes `InvalidParams`, the rest `Other`
    /// (`internal`).
    fn from(e: HostError) -> Self {
        match e {
            HostError::NotFound { .. } | HostError::UnknownTerminal { .. } => {
                DriverError::NotFound {
                    message: e.to_string(),
                }
            }
            HostError::OutsideWorkspace { .. } => DriverError::InvalidParams {
                message: e.to_string(),
            },
            HostError::Refused { .. } | HostError::Io { .. } => DriverError::Other {
                code: "internal".to_owned(),
                message: e.to_string(),
            },
        }
    }
}

/// A host that refuses every call with [`HostError::Refused`]. For drivers
/// whose harness needs no host services, and for tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct NullHost;

fn refused<T>(what: &str) -> Result<T, HostError> {
    Err(HostError::Refused {
        message: format!("this host offers no {what}"),
    })
}

#[async_trait]
impl DriverHost for NullHost {
    async fn read_text_file(
        &self,
        _path: &str,
        _line: Option<u32>,
        _limit: Option<u32>,
    ) -> Result<String, HostError> {
        refused("file access")
    }

    async fn write_text_file(&self, _path: &str, _content: &str) -> Result<(), HostError> {
        refused("file access")
    }

    async fn create_terminal(&self, _spec: TerminalSpec) -> Result<TerminalId, HostError> {
        refused("terminals")
    }

    async fn terminal_output(&self, _id: &TerminalId) -> Result<TerminalOutput, HostError> {
        refused("terminals")
    }

    async fn wait_for_terminal_exit(&self, _id: &TerminalId) -> Result<TerminalExit, HostError> {
        refused("terminals")
    }

    async fn kill_terminal(&self, _id: &TerminalId) -> Result<(), HostError> {
        refused("terminals")
    }

    async fn release_terminal(&self, _id: &TerminalId) -> Result<(), HostError> {
        refused("terminals")
    }
}
