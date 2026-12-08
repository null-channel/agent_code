//! The one error type commands return: a sentence for stderr and an exit
//! status.

use ac_protocol::ErrorObject;

/// Exit status for a general failure.
pub const EXIT_FAILURE: u8 = 1;
/// Exit status when the server cannot be reached, and when what a command
/// is for is on another computer that is not connected (`unavailable`).
pub const EXIT_UNREACHABLE: u8 = 69;
/// Exit status of `run` when the agent waited for an answer no flag gave.
pub const EXIT_NEEDS_INPUT: u8 = 3;
/// Exit status of `run` when the turn was interrupted.
pub const EXIT_INTERRUPTED: u8 = 130;

/// A failed command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CliError {
    /// What went wrong, as a sentence. Empty when the command already said
    /// so.
    pub message: String,
    /// The process exit status.
    pub code: u8,
    /// For `unavailable`: the id of the computer that is not connected.
    /// The message names it by its id until [`crate::commands::machines`]
    /// looks up its name.
    pub machine: Option<String>,
}

impl CliError {
    /// A failure with status 1.
    pub fn new(message: impl Into<String>) -> Self {
        Self::with_code(message, EXIT_FAILURE)
    }

    /// A failure with a chosen status.
    pub fn with_code(message: impl Into<String>, code: u8) -> Self {
        Self {
            message: message.into(),
            code,
            machine: None,
        }
    }

    /// What a call was for is on the computer `machine_id`, which is not
    /// connected.
    pub fn unavailable(machine_id: &str) -> Self {
        Self {
            message: format!("{machine_id} is not connected"),
            code: EXIT_UNREACHABLE,
            machine: Some(machine_id.to_owned()),
        }
    }

    /// The server could not be reached.
    pub fn unreachable(message: impl Into<String>) -> Self {
        Self::with_code(message, EXIT_UNREACHABLE)
    }
}

/// Command results.
pub type CliResult<T = ()> = Result<T, CliError>;

/// A protocol error as one sentence.
pub fn rpc_text(e: &ErrorObject) -> String {
    let mut s = e.message.clone();
    if let Some(d) = e.data.as_ref().and_then(|d| d.detail.as_deref())
        && !s.contains(d)
    {
        s.push_str(": ");
        s.push_str(d);
    }
    s
}

impl From<ac_client::CallError> for CliError {
    fn from(e: ac_client::CallError) -> Self {
        if let Some(id) = e.unavailable_machine() {
            return Self::unavailable(id);
        }
        match e {
            ac_client::CallError::Rpc(o) => Self::new(rpc_text(&o)),
            ac_client::CallError::Closed(why) => {
                Self::unreachable(format!("the connection to the server ended: {why}"))
            }
            other => Self::new(other.to_string()),
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        Self::new(e.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(e: serde_json::Error) -> Self {
        Self::new(format!("JSON: {e}"))
    }
}
