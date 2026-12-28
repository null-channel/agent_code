//! The workspace seam: checkpoints, diffs, revert, scoped file access and
//! worktrees (architecture.md D11, agents.md section 10).
//!
//! [`super::git::GitWorkspace`] implements [`WorkspaceService`] on
//! `ac-workspace`. The default, [`NoWorkspace`], has no checkpoints and no
//! worktrees: everything that needs them answers `unsupported` naming
//! `workspace.checkpoints` (or `workspace.worktrees`), and the session's
//! driver gets a [`LocalHost`] rooted at its workspace.

use std::path::Path;
use std::sync::Arc;

use ac_driver_api::{DriverHost, LocalHost, NullHost};
use ac_protocol::methods::{
    FileDiff, FsListResult, FsReadResult, FsSearchKind, FsSearchResult, WorkspaceCapabilities,
};
use ac_protocol::model::{
    Changes, CheckpointPosition, LineRange, Project, Workspace, WorkspaceSpec,
};
use ac_protocol::{ErrorObject, SessionId, TurnId};
use async_trait::async_trait;

/// The capability named when checkpoints are missing.
pub const CHECKPOINTS: &str = "workspace.checkpoints";
/// The capability named when worktrees are missing.
pub const WORKTREES: &str = "workspace.worktrees";
/// The capability named when scoped file access is missing.
pub const FS: &str = "workspace.fs";

/// Why a workspace operation failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum WorkspaceError {
    /// The service cannot do this here (no git, no checkpoints, ...).
    #[error("unsupported: {capability}")]
    Unsupported {
        /// The capability, for example [`CHECKPOINTS`].
        capability: String,
    },
    /// A path escapes its root or is malformed.
    #[error("invalid path `{path}`")]
    InvalidPath {
        /// The path as given.
        path: String,
    },
    /// The file, directory or checkpoint does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The operation conflicts with the workspace's state.
    #[error("conflict: {0}")]
    Conflict(String),
    /// Anything else (git failed, I/O error).
    #[error("{0}")]
    Failed(String),
    /// The exact protocol error to answer with (an implementation that
    /// already knows the field, id or capability).
    #[error("{0}")]
    Protocol(Box<ErrorObject>),
}

impl WorkspaceError {
    /// `unsupported` naming `capability`.
    pub fn unsupported(capability: &str) -> Self {
        Self::Unsupported {
            capability: capability.to_owned(),
        }
    }

    /// The JSON-RPC error a client sees.
    pub fn to_error_object(&self) -> ErrorObject {
        match self {
            Self::Unsupported { capability } => ErrorObject::unsupported(capability.clone()),
            Self::InvalidPath { path } => {
                ErrorObject::invalid_param("path", format!("path `{path}` escapes its root"))
            }
            Self::NotFound(what) => ErrorObject::not_found(what.clone()),
            Self::Conflict(m) => ErrorObject::conflict(m.clone()),
            Self::Failed(m) => ErrorObject::internal(m.clone()),
            Self::Protocol(e) => (**e).clone(),
        }
    }
}

/// The directory a workspace operation works in.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceCtx {
    /// The project.
    pub project: Project,
    /// The session, when the operation is for one.
    pub session_id: Option<SessionId>,
    /// The absolute directory: the session's workspace path or the project
    /// root.
    pub path: String,
}

/// What [`WorkspaceService::inspect_project`] found about a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFacts {
    /// The root as it should be stored (absolute, normalised).
    pub root: String,
    /// True when it is a git repository.
    pub git: bool,
}

/// The workspace services the server uses. Every method has a default, so
/// an implementation overrides only what it supports.
#[async_trait]
pub trait WorkspaceService: Send + Sync {
    /// The server-wide workspace features, for `initialize`.
    fn capabilities(&self) -> WorkspaceCapabilities {
        WorkspaceCapabilities::default()
    }

    /// Checks a directory given to `project/add`: it must be absolute and
    /// exist. The default also reports `git` when it has a `.git` entry.
    async fn inspect_project(&self, root: &str) -> Result<ProjectFacts, WorkspaceError> {
        let path = Path::new(root);
        if !path.is_absolute() {
            return Err(WorkspaceError::InvalidPath {
                path: root.to_owned(),
            });
        }
        match tokio::fs::metadata(path).await {
            Ok(m) if m.is_dir() => {}
            _ => return Err(WorkspaceError::NotFound(root.to_owned())),
        }
        let git = tokio::fs::metadata(path.join(".git")).await.is_ok();
        let trimmed = root.trim_end_matches('/');
        Ok(ProjectFacts {
            root: if trimmed.is_empty() { "/" } else { trimmed }.to_owned(),
            git,
        })
    }

    /// Creates a git worktree for a new session.
    async fn create_worktree(
        &self,
        project: &Project,
        session_id: &SessionId,
        spec: &WorkspaceSpec,
    ) -> Result<Workspace, WorkspaceError> {
        let _ = (project, session_id, spec);
        Err(WorkspaceError::unsupported(WORKTREES))
    }

    /// Creates a git worktree for a new session whose files start as they
    /// were at `checkpoint` (a fork of a session: the files of the turn it
    /// forks at), while its branch starts at the base. The default ignores
    /// the checkpoint: without checkpoints there is none to start from.
    async fn create_worktree_at(
        &self,
        project: &Project,
        session_id: &SessionId,
        spec: &WorkspaceSpec,
        checkpoint: &str,
    ) -> Result<Workspace, WorkspaceError> {
        let _ = checkpoint;
        self.create_worktree(project, session_id, spec).await
    }

    /// Makes the checkpoints `ids` that session `from` holds belong to the
    /// session in `ctx` (`ctx.path` is the project root) as well, so a
    /// fork's copied turns keep their checkpoints after `from` is deleted.
    async fn share_checkpoints(
        &self,
        ctx: &WorkspaceCtx,
        from: &SessionId,
        ids: &[String],
    ) -> Result<(), WorkspaceError> {
        let _ = (ctx, from, ids);
        Ok(())
    }

    /// Removes a session's worktree. Called for worktree workspaces only.
    /// Without `force` a worktree holding uncommitted work is kept (and an
    /// error returned); `force` is for a worktree the server just made.
    async fn remove_worktree(
        &self,
        project: &Project,
        workspace: &Workspace,
        force: bool,
    ) -> Result<(), WorkspaceError> {
        let _ = (project, workspace, force);
        Ok(())
    }

    /// Forgets a deleted session's checkpoints. `ctx` is the project root.
    async fn forget_session(&self, ctx: &WorkspaceCtx) -> Result<(), WorkspaceError> {
        let _ = ctx;
        Ok(())
    }

    /// True when the workspace's files are exactly those of `checkpoint`
    /// (used after a driver rewound files by itself).
    async fn matches_checkpoint(
        &self,
        ctx: &WorkspaceCtx,
        checkpoint: &str,
    ) -> Result<bool, WorkspaceError> {
        let _ = (ctx, checkpoint);
        Err(WorkspaceError::unsupported(CHECKPOINTS))
    }

    /// Takes a checkpoint of the session's workspace around a turn. `None`
    /// when the workspace has no checkpoints (the default).
    async fn checkpoint(
        &self,
        ctx: &WorkspaceCtx,
        turn_id: &TurnId,
        position: CheckpointPosition,
    ) -> Result<Option<String>, WorkspaceError> {
        let _ = (ctx, turn_id, position);
        Ok(None)
    }

    /// Files and lines changed between two checkpoints.
    async fn changes(
        &self,
        ctx: &WorkspaceCtx,
        before: &str,
        after: &str,
    ) -> Result<Changes, WorkspaceError> {
        let _ = (ctx, before, after);
        Err(WorkspaceError::unsupported(CHECKPOINTS))
    }

    /// Optional checkout context for a review, never used to restore files.
    async fn branch_switch(
        &self,
        _ctx: &WorkspaceCtx,
        _from: &str,
        _to: Option<&str>,
        _initial: Option<String>,
    ) -> Result<Option<ac_workspace::BranchSwitch>, WorkspaceError> {
        Ok(None)
    }

    /// Per-file diffs from checkpoint `from` to checkpoint `to`, or to the
    /// working tree when `to` is `None`.
    async fn diff(
        &self,
        ctx: &WorkspaceCtx,
        from: &str,
        to: Option<&str>,
        paths: Option<&[String]>,
    ) -> Result<Vec<FileDiff>, WorkspaceError> {
        let _ = (ctx, from, to, paths);
        Err(WorkspaceError::unsupported(CHECKPOINTS))
    }

    /// Restores files to a checkpoint (only `paths` when given) and returns
    /// the files it changed, relative to the workspace root. A revert that
    /// fails part way must put the files back as they were before it.
    async fn revert(
        &self,
        ctx: &WorkspaceCtx,
        checkpoint: &str,
        paths: Option<&[String]>,
    ) -> Result<Vec<String>, WorkspaceError> {
        let _ = (ctx, checkpoint, paths);
        Err(WorkspaceError::unsupported(CHECKPOINTS))
    }

    /// Lists a directory relative to the context's path.
    async fn list(&self, ctx: &WorkspaceCtx, path: &str) -> Result<FsListResult, WorkspaceError> {
        let _ = (ctx, path);
        Err(WorkspaceError::unsupported(FS))
    }

    /// Reads a file relative to the context's path, from the working tree or
    /// (with `at`) from a checkpoint.
    async fn read(
        &self,
        ctx: &WorkspaceCtx,
        path: &str,
        range: Option<LineRange>,
        at: Option<&str>,
    ) -> Result<FsReadResult, WorkspaceError> {
        let _ = (ctx, path, range);
        Err(WorkspaceError::unsupported(if at.is_some() {
            CHECKPOINTS
        } else {
            FS
        }))
    }

    /// Searches file names or contents under the context's path.
    async fn search(
        &self,
        ctx: &WorkspaceCtx,
        query: &str,
        kind: &FsSearchKind,
        limit: Option<u32>,
    ) -> Result<FsSearchResult, WorkspaceError> {
        let _ = (ctx, query, kind, limit);
        Err(WorkspaceError::unsupported(FS))
    }

    /// How this service runs git, for the work against a project's remote
    /// (`project/create`, the fetch before a session, `workspace/status`,
    /// `workspace/push`, `workspace/pull_request`). `None`, the default,
    /// when it has no git: those answer `unsupported`.
    fn git(&self) -> Option<ac_workspace::GitConfig> {
        None
    }

    /// The services a session's driver may use, scoped to its workspace.
    /// The default is a [`LocalHost`] rooted at the workspace path (or a
    /// host that refuses everything when the path cannot be opened).
    fn driver_host(&self, ctx: &WorkspaceCtx) -> Arc<dyn DriverHost> {
        match LocalHost::new(&ctx.path) {
            Ok(h) => Arc::new(h),
            Err(_) => Arc::new(NullHost),
        }
    }
}

/// The default workspace service: no checkpoints, no worktrees, no scoped
/// file access.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoWorkspace;

impl WorkspaceService for NoWorkspace {}
