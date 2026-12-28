//! [`GitWorkspace`]: the workspace seam on `ac-workspace` (agents.md
//! section 10, architecture.md D11).
//!
//! Checkpoints are commits behind hidden refs, named here by commit id (the
//! id stored in `Turn.checkpoint`), so a fork's copied turns keep working.
//! Session worktrees live under `<data_dir>/worktrees/`. In a directory that
//! is not a git repository there are no checkpoints (turns run without
//! them) and every checkpoint method answers `unsupported`, while `fs/*`
//! keeps working.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ac_protocol::methods::{
    FileDiff, FsListResult, FsReadResult, FsSearchKind, FsSearchResult, WorkspaceCapabilities,
};
use ac_protocol::model::{
    Changes, CheckpointPosition, LineRange, Project, Workspace, WorkspaceSpec,
};
use ac_protocol::{SessionId, TurnId};
use ac_workspace::{Point, Side, WorkspaceOptions, WorktreeRequest};
use async_trait::async_trait;

use super::workspace::{ProjectFacts, WorkspaceCtx, WorkspaceError, WorkspaceService};

/// The directory under the data directory that holds session worktrees.
pub const WORKTREES_DIR: &str = "worktrees";

fn wrap(e: ac_workspace::WorkspaceError) -> WorkspaceError {
    WorkspaceError::Protocol(Box::new(e.to_error_object()))
}

/// The workspace service on git.
pub struct GitWorkspace {
    worktrees: PathBuf,
    options: WorkspaceOptions,
    open: Mutex<HashMap<String, ac_workspace::Workspace>>,
}

impl std::fmt::Debug for GitWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitWorkspace")
            .field("worktrees", &self.worktrees)
            .finish_non_exhaustive()
    }
}

impl GitWorkspace {
    /// A service keeping session worktrees under `<data_dir>/worktrees`.
    pub fn new(data_dir: impl AsRef<Path>, options: WorkspaceOptions) -> Self {
        Self {
            worktrees: data_dir.as_ref().join(WORKTREES_DIR),
            options,
            open: Mutex::new(HashMap::new()),
        }
    }

    /// The directory session worktrees are created in.
    pub fn worktrees_dir(&self) -> &Path {
        &self.worktrees
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, ac_workspace::Workspace>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The workspace for a root, opened once and kept.
    async fn at(&self, root: &str) -> Result<ac_workspace::Workspace, WorkspaceError> {
        if let Some(w) = self.lock().get(root) {
            return Ok(w.clone());
        }
        let w = ac_workspace::Workspace::open(root, self.options.clone())
            .await
            .map_err(|e| match e {
                ac_workspace::WorkspaceError::Io { .. } => {
                    WorkspaceError::NotFound(root.to_owned())
                }
                other => wrap(other),
            })?;
        self.lock().insert(root.to_owned(), w.clone());
        Ok(w)
    }

    fn session(ctx: &WorkspaceCtx) -> SessionId {
        // Points by commit id do not depend on the session; a project-level
        // call still needs some id for the API.
        ctx.session_id.clone().unwrap_or_else(SessionId::generate)
    }
}

#[async_trait]
impl WorkspaceService for GitWorkspace {
    fn capabilities(&self) -> WorkspaceCapabilities {
        WorkspaceCapabilities {
            checkpoints: true,
            worktrees: true,
            push: true,
        }
    }

    fn git(&self) -> Option<ac_workspace::GitConfig> {
        Some(self.options.git.clone())
    }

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
        let trimmed = root.trim_end_matches('/');
        let root = if trimmed.is_empty() { "/" } else { trimmed }.to_owned();
        let git = self.at(&root).await?.has_checkpoints();
        Ok(ProjectFacts { root, git })
    }

    async fn create_worktree(
        &self,
        project: &Project,
        session_id: &SessionId,
        spec: &WorkspaceSpec,
    ) -> Result<Workspace, WorkspaceError> {
        let ws = self.at(&project.root).await?;
        let request = WorktreeRequest {
            name: session_id.to_string(),
            branch: spec.branch.clone(),
            base_ref: spec.base_ref.clone(),
        };
        let w = ws
            .create_worktree(&self.worktrees, request)
            .await
            .map_err(wrap)?;
        Ok(Workspace::Worktree(w))
    }

    async fn create_worktree_at(
        &self,
        project: &Project,
        session_id: &SessionId,
        spec: &WorkspaceSpec,
        checkpoint: &str,
    ) -> Result<Workspace, WorkspaceError> {
        let ws = self.at(&project.root).await?;
        let request = WorktreeRequest {
            name: session_id.to_string(),
            branch: spec.branch.clone(),
            base_ref: spec.base_ref.clone(),
        };
        let w = ws
            .create_worktree_at(
                &self.worktrees,
                request,
                session_id,
                Point::Checkpoint(checkpoint.to_owned()),
            )
            .await
            .map_err(wrap)?;
        Ok(Workspace::Worktree(w))
    }

    async fn share_checkpoints(
        &self,
        ctx: &WorkspaceCtx,
        from: &SessionId,
        ids: &[String],
    ) -> Result<(), WorkspaceError> {
        let Some(to) = &ctx.session_id else {
            return Ok(());
        };
        let ws = self.at(&ctx.path).await?;
        if !ws.has_checkpoints() || ids.is_empty() {
            return Ok(());
        }
        ws.share_checkpoints(from, to, ids.to_vec())
            .await
            .map_err(wrap)?;
        Ok(())
    }

    async fn remove_worktree(
        &self,
        project: &Project,
        workspace: &Workspace,
        force: bool,
    ) -> Result<(), WorkspaceError> {
        let Some(path) = workspace.path() else {
            return Ok(());
        };
        let ws = self.at(&project.root).await?;
        let removed = ws
            .remove_worktree(&self.worktrees, path, force)
            .await
            .map_err(wrap)?;
        self.lock().remove(path);
        if let Some(e) = removed.branch_error {
            tracing::warn!(error = %e, "the worktree's branch was kept");
        }
        Ok(())
    }

    async fn forget_session(&self, ctx: &WorkspaceCtx) -> Result<(), WorkspaceError> {
        let (Some(sid), ws) = (&ctx.session_id, self.at(&ctx.path).await?) else {
            return Ok(());
        };
        if !ws.has_checkpoints() {
            return Ok(());
        }
        ws.delete_checkpoints(sid).await.map_err(wrap)?;
        Ok(())
    }

    async fn checkpoint(
        &self,
        ctx: &WorkspaceCtx,
        turn_id: &TurnId,
        position: CheckpointPosition,
    ) -> Result<Option<String>, WorkspaceError> {
        let ws = self.at(&ctx.path).await?;
        if !ws.has_checkpoints() {
            return Ok(None);
        }
        let side = match position {
            CheckpointPosition::Before => Side::Before,
            CheckpointPosition::After => Side::After,
            CheckpointPosition::Unknown(p) => {
                return Err(WorkspaceError::Failed(format!(
                    "unknown checkpoint position `{p}`"
                )));
            }
        };
        let cp = ws
            .checkpoint(&Self::session(ctx), turn_id, side)
            .await
            .map_err(wrap)?;
        Ok(Some(cp.id))
    }

    async fn changes(
        &self,
        ctx: &WorkspaceCtx,
        before: &str,
        after: &str,
    ) -> Result<Changes, WorkspaceError> {
        let ws = self.at(&ctx.path).await?;
        ws.changes(
            &Self::session(ctx),
            Point::Checkpoint(before.to_owned()),
            Point::Checkpoint(after.to_owned()),
        )
        .await
        .map_err(wrap)
    }

    async fn branch_switch(
        &self,
        ctx: &WorkspaceCtx,
        from: &str,
        to: Option<&str>,
        initial: Option<String>,
    ) -> Result<Option<ac_workspace::BranchSwitch>, WorkspaceError> {
        self.at(&ctx.path)
            .await?
            .branch_switch(from.to_owned(), to.map(str::to_owned), initial)
            .await
            .map_err(wrap)
    }

    async fn diff(
        &self,
        ctx: &WorkspaceCtx,
        from: &str,
        to: Option<&str>,
        paths: Option<&[String]>,
    ) -> Result<Vec<FileDiff>, WorkspaceError> {
        let ws = self.at(&ctx.path).await?;
        let to = to.map_or(Point::Now, |t| Point::Checkpoint(t.to_owned()));
        let r = ws
            .diff(
                &Self::session(ctx),
                Point::Checkpoint(from.to_owned()),
                to,
                paths.map(<[String]>::to_vec),
            )
            .await
            .map_err(wrap)?;
        Ok(r.files)
    }

    async fn revert(
        &self,
        ctx: &WorkspaceCtx,
        checkpoint: &str,
        paths: Option<&[String]>,
    ) -> Result<Vec<String>, WorkspaceError> {
        let ws = self.at(&ctx.path).await?;
        let sid = Self::session(ctx);
        match ws
            .revert(
                &sid,
                Point::Checkpoint(checkpoint.to_owned()),
                paths.map(<[String]>::to_vec),
            )
            .await
        {
            Ok(outcome) => Ok(outcome.files),
            Err(ac_workspace::WorkspaceError::RevertIncomplete { safety, source }) => {
                // Put back what the failed revert changed.
                match ws.restore_safety(&sid, &safety.git_ref).await {
                    Ok(_) => Err(WorkspaceError::Failed(format!(
                        "the revert failed part way ({source}); the files were put back as \
                         they were before it"
                    ))),
                    Err(e) => Err(WorkspaceError::Failed(format!(
                        "the revert failed part way ({source}) and putting the files back \
                         failed too ({e}); the state before the revert is in `{}`",
                        safety.git_ref
                    ))),
                }
            }
            Err(e) => Err(wrap(e)),
        }
    }

    async fn matches_checkpoint(
        &self,
        ctx: &WorkspaceCtx,
        checkpoint: &str,
    ) -> Result<bool, WorkspaceError> {
        let ws = self.at(&ctx.path).await?;
        ws.matches_checkpoint(
            &Self::session(ctx),
            Point::Checkpoint(checkpoint.to_owned()),
        )
        .await
        .map_err(wrap)
    }

    async fn list(&self, ctx: &WorkspaceCtx, path: &str) -> Result<FsListResult, WorkspaceError> {
        self.at(&ctx.path).await?.fs_list(path).await.map_err(wrap)
    }

    async fn read(
        &self,
        ctx: &WorkspaceCtx,
        path: &str,
        range: Option<LineRange>,
        at: Option<&str>,
    ) -> Result<FsReadResult, WorkspaceError> {
        let ws = self.at(&ctx.path).await?;
        match at {
            None => ws.fs_read(path, range).await.map_err(wrap),
            Some(cp) => ws
                .read_at(
                    &Self::session(ctx),
                    Point::Checkpoint(cp.to_owned()),
                    path,
                    range,
                )
                .await
                .map_err(wrap),
        }
    }

    async fn search(
        &self,
        ctx: &WorkspaceCtx,
        query: &str,
        kind: &FsSearchKind,
        limit: Option<u32>,
    ) -> Result<FsSearchResult, WorkspaceError> {
        self.at(&ctx.path)
            .await?
            .fs_search(query, kind.clone(), limit)
            .await
            .map_err(wrap)
    }
}
