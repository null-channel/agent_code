//! Move the conversation, never the working files. The session actor
//! serializes this with starting a turn, forking and changing configuration.

use ac_protocol::events::EventPayload;
use ac_protocol::methods::SessionUpdateResult;
use ac_protocol::model::{
    PermissionMode, SessionConfig, SessionPatch, SessionStatus, Workspace, WorkspaceMode,
    WorkspaceSpec,
};
use ac_protocol::{ErrorObject, ProjectId, SessionId};

use super::{Actor, create, link};
use crate::error::driver_error;
use crate::server::{memory, session_agent};
use crate::services::WorkspaceCtx;

impl Actor {
    pub(super) async fn move_session(
        &mut self,
        from: ProjectId,
        to: ProjectId,
    ) -> Result<SessionUpdateResult, ErrorObject> {
        crate::questions::require_workspace(&self.project.id)?;
        crate::questions::require_workspace(&to)?;
        if self.project.id != from {
            return Err(ErrorObject::conflict("This session has already moved."));
        }
        if from == to {
            return Err(ErrorObject::invalid_param(
                "project_id",
                "Choose another project.",
            ));
        }
        if self.session.status != SessionStatus::Idle
            || self.turn.is_some()
            || !self.requests.is_empty()
            || !self.items.is_empty()
        {
            return Err(ErrorObject::conflict(
                "Wait for the session to become idle before moving it.",
            ));
        }
        if self
            .shared
            .bindings
            .is_bound(&self.shared.db, &self.sid)
            .await?
        {
            return Err(ErrorObject::invalid_state(
                "This session uses an agent defined only in its original project.",
            ));
        }
        let project = session_agent::settled_project(&self.shared, &to)
            .await?
            .ok_or_else(|| ErrorObject::not_found(to.as_str()))?;
        if project.archived {
            return Err(ErrorObject::invalid_state(
                "Unarchive the destination project first.",
            ));
        }
        self.shared
            .services
            .workspace
            .inspect_project(&project.root)
            .await
            .map_err(|e| e.to_error_object())?;
        let mut moved = self.session.clone();
        moved.project_id = to;
        let agent = session_agent::for_session(&self.shared, &moved).await?;
        let sid = self.sid.clone();
        let (resume, turns) = self
            .shared
            .db
            .rpc(move |s| async move {
                Ok((
                    s.resume_token(sid.clone()).await?,
                    s.session_turns(sid).await?,
                ))
            })
            .await?;
        let resume = resume.filter(|_| self.session.capabilities.resume);
        if !turns.is_empty() && resume.is_none() {
            return Err(ErrorObject::invalid_state(
                "This agent cannot resume the conversation in another project.",
            ));
        }

        let worktree = project.git && matches!(self.session.workspace, Workspace::Worktree(_));
        let spec = worktree.then(|| WorkspaceSpec {
            mode: WorkspaceMode::Worktree,
            ..Default::default()
        });
        // The original worktree (including any uncommitted work) still
        // owns its directory and branch. Allocate a fresh name for this one.
        moved.workspace =
            create::make_workspace(&self.shared, &project, &SessionId::generate(), spec).await?;
        let ctx = WorkspaceCtx {
            path: moved.workspace.path().unwrap_or(&project.root).to_owned(),
            project,
            session_id: Some(self.sid.clone()),
        };
        // Never attach two drivers to the same conversation. On failure
        // the old session can reopen normally from its unchanged store row.
        if let Some(driver) = self.driver.take() {
            driver.close(self.timeout()).await;
        }
        self.held.clear();
        self.item_ids.clear();
        self.request_ids.clear();
        self.restart_pending = false;

        // A resume may otherwise inherit full access from the old
        // conversation. Keep a read-only plan, otherwise request Ask.
        let permission_mode = match moved.config.permission_mode {
            Some(PermissionMode::Plan) => Some(PermissionMode::Plan),
            _ if moved
                .capabilities
                .permission_modes
                .contains(&PermissionMode::Ask) =>
            {
                Some(PermissionMode::Ask)
            }
            _ => agent.def.default_config.permission_mode.clone(),
        };
        let config = SessionConfig {
            permission_mode,
            model: moved.config.model.clone(),
            effort: moved.config.effort.clone(),
            ..agent.def.default_config.clone()
        };
        let opened = match link::open(
            &self.shared,
            &agent,
            &ctx,
            config,
            resume,
            self.title_for_driver(),
        )
        .await
        {
            Ok(o) => o,
            Err(e) => {
                create::cleanup(&self.shared, &ctx.project, &moved.workspace).await;
                return Err(driver_error(&e));
            }
        };
        if !turns.is_empty() && (!opened.capabilities.resume || opened.ready.resume_token.is_none())
        {
            opened.link.close(self.timeout()).await;
            create::cleanup(&self.shared, &ctx.project, &moved.workspace).await;
            return Err(ErrorObject::invalid_state(
                "The destination agent cannot resume this session.",
            ));
        }
        moved.config = opened.ready.config;
        moved.config.auto_push = None;
        moved.capabilities = opened.capabilities;
        moved.updated_at = self.shared.now();
        let patch = SessionPatch {
            workspace: Some(moved.workspace.clone()),
            updated_at: Some(moved.updated_at),
            ..Default::default()
        };
        let mut batch = self.batch();
        batch.put_session(moved.clone());
        batch.set_resume_token(opened.ready.resume_token);
        // A source checkpoint must never be used for diff, revert or
        // fork in another repository, even if that commit exists there.
        for mut t in turns {
            if t.checkpoint.take().is_some() {
                batch.put_turn(t);
            }
        }
        batch.append_event_at(moved.updated_at, EventPayload::SessionUpdated(patch));
        if let Err(e) = self.commit(batch).await {
            opened.link.close(self.timeout()).await;
            create::cleanup(&self.shared, &ctx.project, &moved.workspace).await;
            return Err(e);
        }
        if let Some(access) = self.access_store() {
            access.forget(&self.sid);
        }
        self.forget_checkpoints().await;
        self.forget_project_baseline().await;
        self.project = ctx.project;
        self.agent = Some(agent);
        self.driver = Some(opened.link);
        memory::lock(&self.notes).pending_notices.clear();
        self.settle_config_baseline().await;
        Ok(SessionUpdateResult {
            session: self.session.clone(),
        })
    }
}
