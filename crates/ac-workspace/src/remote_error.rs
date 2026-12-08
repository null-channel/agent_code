//! Errors of the operations that reach a remote or run `gh`.
//!
//! Every message and detail here has had credentials scrubbed from it
//! before it was built (see [`crate::remote_url::scrub`]).

use std::io;
use std::time::Duration;

use ac_protocol::{ErrorData, ErrorObject};

/// Why a remote operation failed.
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// A param is malformed (`invalid_params` with the field).
    #[error("invalid `{field}`: {message}")]
    InvalidParam {
        /// The param.
        field: String,
        /// What is wrong.
        message: String,
    },
    /// The work cannot be done in this state (`invalid_state`): no
    /// repository, no `origin`, no branch, the default branch.
    #[error("{0}")]
    State(String),
    /// Something is in the way (`conflict`): a directory that exists, a
    /// push the remote refuses because it has commits the branch lacks.
    #[error("{message}")]
    Conflict {
        /// What is in the way.
        message: String,
        /// The end of what the program printed, when it printed something.
        detail: Option<String>,
    },
    /// A program could not be started.
    #[error("could not run `{program}`: {source}")]
    Spawn {
        /// The program.
        program: String,
        /// The operating system's error.
        source: io::Error,
    },
    /// A program ran and failed (`invalid_state` with `data.detail`).
    #[error("`{what}` failed")]
    Failed {
        /// The command, without its arguments (`git clone`, `gh repo
        /// create`).
        what: String,
        /// The end of what it printed, credentials removed.
        detail: String,
    },
    /// A program ran out of time and was stopped, with its process group.
    #[error("`{what}` took longer than {}s and was stopped", limit.as_secs())]
    TimedOut {
        /// The command.
        what: String,
        /// The time limit.
        limit: Duration,
        /// The end of what it printed before it was stopped.
        detail: String,
    },
    /// The program printed something this crate could not read.
    #[error("unexpected output from `{what}`: {detail}")]
    Parse {
        /// The command.
        what: String,
        /// What was wrong.
        detail: String,
    },
    /// A file-system operation failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The operating system's error.
        source: io::Error,
    },
}

impl RemoteError {
    pub(crate) fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn param(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::InvalidParam {
            field: field.into(),
            message: message.into(),
        }
    }

    /// The end of what the program printed, when there is one.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Failed { detail, .. } | Self::TimedOut { detail, .. } => {
                Some(detail.as_str()).filter(|d| !d.is_empty())
            }
            Self::Conflict { detail, .. } => detail.as_deref().filter(|d| !d.is_empty()),
            _ => None,
        }
    }

    /// The error in one sentence with the end of what the program printed,
    /// for a `workspace.pushed` event.
    pub fn sentence(&self) -> String {
        match self.detail() {
            Some(d) => format!("{self}: {d}"),
            None => self.to_string(),
        }
    }

    /// The protocol error it maps to:
    ///
    /// - a bad param: `invalid_params` with `data.field`
    /// - something in the way, a refused push: `conflict`
    /// - a failed or stopped program, and a state the work cannot be done
    ///   in: `invalid_state`, the end of the output in `data.detail`
    /// - a program that could not be started, unreadable output, a
    ///   file-system error: `internal_error`
    pub fn to_error_object(&self) -> ErrorObject {
        let message = self.to_string();
        let with_detail = |e: ErrorObject| match self.detail() {
            Some(d) => e.with_data(ErrorData {
                detail: Some(d.to_owned()),
                ..ErrorData::default()
            }),
            None => e,
        };
        match self {
            Self::InvalidParam { field, .. } => ErrorObject::invalid_param(field.clone(), message),
            Self::Conflict { .. } => with_detail(ErrorObject::conflict(message)),
            Self::State(_) | Self::Failed { .. } | Self::TimedOut { .. } => {
                with_detail(ErrorObject::invalid_state(message))
            }
            Self::Spawn { .. } | Self::Parse { .. } | Self::Io { .. } => {
                ErrorObject::internal(message)
            }
        }
    }
}

impl From<RemoteError> for ErrorObject {
    fn from(e: RemoteError) -> Self {
        e.to_error_object()
    }
}
