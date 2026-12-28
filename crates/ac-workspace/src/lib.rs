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
//! # Untrusted repositories
//!
//! A repository may have been cloned a moment ago, or written into by an
//! agent, so nothing in it may run a program or open a connection when this
//! crate runs git there. Every invocation overrides, on the command line and
//! in the environment and without changing the repository: hooks (the hooks
//! directory, `core.hooksPath` and hooks named in configuration), the
//! file-system monitor, every clean, smudge and process filter driver the
//! configuration defines (listed before each command, includes followed),
//! external diff and text conversion, editors, pagers, askpass, credential
//! helpers, submodule recursion, automatic maintenance and signing, and it
//! refuses every transport and lazy fetches from a promisor remote. The
//! full list of routes, and what closes each, is in `src/harden.rs`. File
//! names, branch names and refs are passed so that git never reads them as
//! options or revision syntax: paths after `--` and literally, branch and
//! base names checked with `check-ref-format`, checkpoint ids as full object
//! ids only.
//!
//! What a person notices: with no filter running, a checkpoint holds every
//! file exactly as it is on disk and a revert writes those bytes back. In a
//! repository that uses a filter-based extension such as Git LFS or
//! `git-crypt`, a checkpoint therefore stores the large (or decrypted) file
//! itself rather than its pointer (or ciphertext), which takes more room in
//! the object store, and a new session worktree has the stored form (the
//! LFS pointer) of such files until the user runs the extension's own
//! checkout there. Diffs never use a repository's diff drivers. Line-ending
//! conversion and `ident`, which run no program, behave as git does them.
//!
//! In a directory that is not a git repository every git-backed method
//! fails with [`WorkspaceError::CheckpointsUnavailable`], which maps to
//! `unsupported` with `data.capability` `workspace.checkpoints`; `fs_*`
//! still works. Every error converts to a protocol [`ErrorObject`] with
//! [`WorkspaceError::to_error_object`].
//!
//! [`ErrorObject`]: ac_protocol::ErrorObject

mod blob;
mod branch;
mod checkpoint;
mod diff;
mod error;
mod fs;
mod git;
mod gitlink;
mod harden;
mod make;
mod net;
mod origin;
mod outgoing;
mod pull;
mod rebase;
mod remote_error;
mod remote_git;
pub mod remote_url;
mod repo;
mod revert;
mod review;
mod service;
mod share;
mod snapshot;
mod worktree;

pub use branch::{BranchStatus, Forward, PushAttempt};
pub use make::FIRST_COMMIT_MESSAGE;
pub use net::find_program;
pub use origin::{NOT_A_REPO_TTL, OriginCache};
pub use outgoing::{MAX_OUTGOING_COMMITS, MAX_OUTGOING_FILES, Outgoing};
pub use pull::PullRequestSpec;
pub use remote_error::RemoteError;
pub use remote_git::{NetLimits, RemoteGit};

pub use checkpoint::{Checkpoint, Point, Side, is_checkpoint_ref};
pub use error::{CHECKPOINTS_CAPABILITY, GitError, Result, RevertBlock, WorkspaceError};
pub use fs::FsLimits;
pub use git::{GitConfig, MIN_GIT_VERSION};
pub use repo::{CHECKPOINT_REF_ROOT, RepoInfo};
pub use revert::RevertOutcome;
pub use review::BranchSwitch;
pub use service::{Workspace, WorkspaceOptions};
pub use worktree::{
    CREATED_BRANCH_MARKER, DEFAULT_BRANCH_PREFIX, WorktreeInfo, WorktreeRemoval, WorktreeRequest,
};
