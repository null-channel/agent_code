//! `ac-workspace`: checkpoints as hidden git refs, diffs between them,
//! revert, session worktrees and scoped file access.
//!
//! Owner: C4 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` section 10; `docs/architecture.md` D11;
//! `docs/protocol.md` section 6 (`workspace/*`, `fs/*`).
//!
//! The server opens one [`Workspace`] per root (a project root or a
//! session's worktree) and calls it:
//!
//! - [`Workspace::checkpoint`] before and after every turn; the returned id
//!   goes into `Turn.checkpoint`, and [`Workspace::turn_changes`] gives the
//!   turn's Changes number (metrics.md 1.1).
//! - [`Workspace::diff_params`] for `workspace/diff`,
//!   [`Workspace::revert_to_turn`] for the file half of `workspace/revert`.
//! - [`Workspace::fs_list`], [`Workspace::fs_read_params`] and
//!   [`Workspace::fs_search`] for `fs/*`.
//! - [`Workspace::create_worktree`] and [`Workspace::remove_worktree`] for
//!   sessions with a worktree; [`Workspace::create_worktree_at`] for a fork
//!   whose worktree starts from the files at a checkpoint.
//! - [`Workspace::share_checkpoints`] when a session is forked, so the
//!   fork holds the checkpoints its copied turns name, and
//!   [`Workspace::delete_checkpoints`] when a session is deleted.
//!
//! Git is driven through the `git` program as a child process. A checkpoint
//! is a parentless commit of the working tree (tracked files plus untracked
//! files that are not ignored), built in a temporary index and held by a ref
//! under `refs/agentcode/checkpoints/<session>/`, written without a reflog.
//! The user's index, branch, stash and working tree are never touched by a
//! checkpoint or a diff.
//!
//! In a directory that is not a git repository every git-backed method
//! fails with [`WorkspaceError::CheckpointsUnavailable`], which maps to
//! `unsupported` with `data.capability` `workspace.checkpoints`; `fs_*`
//! still works. Every error converts to a protocol [`ErrorObject`] with
//! [`WorkspaceError::to_error_object`].
//!
//! [`ErrorObject`]: ac_protocol::ErrorObject

mod blob;
mod checkpoint;
mod diff;
mod error;
mod fs;
mod git;
mod repo;
mod revert;
mod service;
mod share;
mod snapshot;
mod worktree;

pub use checkpoint::{Checkpoint, Point, Side, is_checkpoint_ref};
pub use error::{CHECKPOINTS_CAPABILITY, GitError, Result, RevertBlock, WorkspaceError};
pub use fs::FsLimits;
pub use git::{GitConfig, MIN_GIT_VERSION};
pub use repo::{CHECKPOINT_REF_ROOT, RepoInfo};
pub use revert::RevertOutcome;
pub use service::{Workspace, WorkspaceOptions};
pub use worktree::{
    CREATED_BRANCH_MARKER, DEFAULT_BRANCH_PREFIX, WorktreeInfo, WorktreeRemoval, WorktreeRequest,
};
