//! Typed errors and their mapping to protocol error objects.

use std::io;
use std::path::PathBuf;

use ac_protocol::{ErrorData, ErrorObject};

/// The capability name used in `unsupported` errors when the project is not
/// a git repository (protocol.md section 6).
pub const CHECKPOINTS_CAPABILITY: &str = "workspace.checkpoints";

/// A failed `git` invocation.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The `git` program could not be started.
    #[error("could not run `{program}`: {source}")]
    Spawn {
        /// The program that was run.
        program: String,
        /// The operating system's error.
        source: io::Error,
    },
    /// `git` ran and exited unsuccessfully.
    #[error("`git {command}` failed ({status}): {stderr}")]
    Failed {
        /// The arguments, joined by spaces.
        command: String,
        /// The exit status, as text.
        status: String,
        /// What git wrote to standard error, trimmed.
        stderr: String,
    },
    /// Reading from or writing to the child failed.
    #[error("i/o with `git {command}` failed: {source}")]
    Pipe {
        /// The arguments, joined by spaces.
        command: String,
        /// The operating system's error.
        source: io::Error,
    },
    /// Git printed something this crate could not parse.
    #[error("unexpected output from `git {command}`: {detail}")]
    Parse {
        /// The arguments, joined by spaces.
        command: String,
        /// What was wrong.
        detail: String,
    },
}

/// Why a revert refused to run. Each reason names work that the revert would
/// destroy and that no checkpoint holds.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RevertBlock {
    /// A merge, rebase, cherry-pick, revert or `git am` is in progress. Its
    /// state lives outside the working tree and a checkpoint cannot hold it.
    #[error("a {0} is in progress; finish or abort it first")]
    OperationInProgress(String),
    /// The index has unresolved conflicts; their stages are not in any
    /// checkpoint.
    #[error("the index has unresolved conflicts (for example `{0}`); resolve them first")]
    UnmergedPaths(String),
    /// Restoring `path` would overwrite or remove an ignored file, which
    /// checkpoints do not record.
    #[error("restoring `{path}` would overwrite the ignored file or directory `{blocker}`")]
    IgnoredInTheWay {
        /// The file being restored.
        path: String,
        /// The ignored file or directory that is in the way.
        blocker: String,
    },
    /// `path` is a submodule or nested repository, whose content checkpoints
    /// do not record.
    #[error("`{0}` is a submodule or nested repository; it cannot be reverted")]
    Submodule(String),
}

/// Everything that can go wrong in this crate.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// Checkpoints, diffs, revert and worktrees need a git repository.
    #[error("checkpoints are unavailable: {reason}")]
    CheckpointsUnavailable {
        /// Why (not a git repository, git not installed, ...).
        reason: String,
    },
    /// No checkpoint exists at that point.
    #[error("no checkpoint for `{point}`")]
    CheckpointNotFound {
        /// The point: `start`, a turn id, or a checkpoint id.
        point: String,
    },
    /// A param is malformed.
    #[error("invalid `{field}`: {message}")]
    InvalidParam {
        /// The param, as a dotted path.
        field: String,
        /// What is wrong with it.
        message: String,
    },
    /// A path resolves outside its allowed root, through `..`, an absolute
    /// path or a symbolic link.
    #[error("`{path}` is outside the workspace root")]
    PathEscapes {
        /// The param holding the path.
        field: String,
        /// The path as given.
        path: String,
    },
    /// A path names nothing.
    #[error("`{path}` does not exist")]
    PathNotFound {
        /// The param holding the path.
        field: String,
        /// The path as given.
        path: String,
    },
    /// A path names the wrong kind of thing (a directory where a file was
    /// expected, or the reverse).
    #[error("`{path}` is not a {expected}")]
    WrongKind {
        /// The param holding the path.
        field: String,
        /// The path as given.
        path: String,
        /// `file` or `directory`.
        expected: &'static str,
    },
    /// The revert would lose work no checkpoint holds.
    #[error("revert refused: {0}")]
    RevertBlocked(RevertBlock),
    /// Something already exists where a worktree or branch would be created.
    #[error("{0}")]
    AlreadyExists(String),
    /// The worktree is not one of this repository's worktrees.
    #[error("`{0}` is not a worktree of this repository")]
    WorktreeNotFound(PathBuf),
    /// The worktree has uncommitted changes and `force` was not set.
    #[error("the worktree `{0}` has uncommitted or untracked changes")]
    WorktreeDirty(PathBuf),
    /// A `git` command failed.
    #[error(transparent)]
    Git(#[from] GitError),
    /// A filesystem operation failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The operating system's error.
        source: io::Error,
    },
    /// A background task panicked or was cancelled.
    #[error("workspace task failed: {0}")]
    Task(String),
}

/// Shorthand.
pub type Result<T, E = WorkspaceError> = std::result::Result<T, E>;

impl WorkspaceError {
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

    /// The protocol error this maps to (protocol.md section 10).
    ///
    /// - checkpoints unavailable: `unsupported`, `data.capability`
    ///   `workspace.checkpoints`
    /// - a bad, escaping, missing or wrong-kind path and other bad params:
    ///   `invalid_params` with `data.field`
    /// - a missing checkpoint or worktree: `not_found` with `data.id`
    /// - a blocked revert, an existing worktree or branch, a dirty worktree:
    ///   `conflict` with the reason in the message and `data.detail`
    /// - git, i/o and task failures: `internal_error`
    pub fn to_error_object(&self) -> ErrorObject {
        let message = self.to_string();
        match self {
            Self::CheckpointsUnavailable { reason } => {
                let mut e = ErrorObject::unsupported(CHECKPOINTS_CAPABILITY);
                e.message = format!("checkpoints are unavailable: {reason}");
                e
            }
            Self::CheckpointNotFound { point } => {
                let mut e = ErrorObject::not_found(point.clone());
                e.message = message;
                e
            }
            Self::InvalidParam { field, .. }
            | Self::PathEscapes { field, .. }
            | Self::PathNotFound { field, .. }
            | Self::WrongKind { field, .. } => ErrorObject::invalid_param(field.clone(), message),
            Self::WorktreeNotFound(path) => {
                let mut e = ErrorObject::not_found(path.display().to_string());
                e.message = message;
                e
            }
            Self::RevertBlocked(_) | Self::AlreadyExists(_) | Self::WorktreeDirty(_) => {
                ErrorObject::conflict(message.clone()).with_data(ErrorData {
                    detail: Some(message),
                    ..ErrorData::default()
                })
            }
            Self::Git(_) | Self::Io { .. } | Self::Task(_) => ErrorObject::internal(message),
        }
    }
}

impl From<&WorkspaceError> for ErrorObject {
    fn from(e: &WorkspaceError) -> Self {
        e.to_error_object()
    }
}

impl From<WorkspaceError> for ErrorObject {
    fn from(e: WorkspaceError) -> Self {
        e.to_error_object()
    }
}
