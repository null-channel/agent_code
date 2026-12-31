//! Opening and reopening the driver, configuration, update and delete.

use ac_driver_api::protocol::DriverError;
use ac_protocol::events::{EventPayload, SessionDeletedData};
use ac_protocol::methods::{SessionSetConfigResult, SessionUpdateResult};
use ac_protocol::model::{ConfigEffect, ConfigValue, SessionPatch, SessionSummary, Workspace};
use ac_protocol::{ErrorObject, Timestamp};

use super::Actor;
use super::link::{self, timed};
use crate::error::driver_error;
use crate::maintenance;
use crate::server::memory;

impl Actor {
    /// Makes sure a driver session is open, opening (resuming when the
    /// driver declares `resume`) one if not, and applying a pending
    /// `restart_required` change when no turn runs.
    pub(super) async fn ensure_driver(&mut self) -> Result<(), ErrorObject> {
        if self.driver.is_some() {
            if self.restart_pending && self.turn.is_none() {
                self.reopen_driver().await?;
            }
            return Ok(());
        }
        self.open_driver_session().await
    }

    /// Closes the driver session and opens it again with the stored resume
    /// token and the current configuration.
    pub(super) async fn reopen_driver(&mut self) -> Result<(), ErrorObject> {
        self.restart_pending = false;
        if let Some(l) = self.driver.take() {
            l.close(self.timeout()).await;
        }
        self.open_driver_session().await
    }

    async fn open_driver_session(&mut self) -> Result<(), ErrorObject> {
        // Looked up again at every open: a trusted project's changed files
        // take effect here, and a withdrawn trust is refused here.
        let agent = crate::server::session_agent::for_session(&self.shared, &self.session).await?;
        self.agent = Some(agent.clone());
        let resume = if self.session.capabilities.resume {
            let sid = self.sid.clone();
            self.shared
                .db
                .rpc(move |s| async move { s.resume_token(sid).await })
                .await?
        } else {
            None
        };
        let ctx = self.ctx();
        let opened = link::open(
            &self.shared,
            &agent,
            &ctx,
            self.session.config.clone(),
            resume,
            self.title_for_driver(),
        )
        .await
        .map_err(|e| driver_error(&e))?;
        self.driver = Some(opened.link);
        self.item_ids.clear();
        self.restart_pending = false;
        let mut batch = self.batch();
        batch.set_resume_token(opened.ready.resume_token);
        let config = self.keep_server_settings(opened.ready.config);
        let config_changed = config != self.session.config;
        let caps_changed = opened.capabilities != self.session.capabilities;
        if config_changed || caps_changed {
            self.add_patch(
                &mut batch,
                SessionPatch {
                    config: config_changed.then_some(config),
                    capabilities: caps_changed.then_some(opened.capabilities),
                    ..SessionPatch::default()
                },
            );
        }
        self.commit(batch).await
    }

    pub(super) async fn set_config(
        &mut self,
        key: String,
        value: ConfigValue,
    ) -> Result<SessionSetConfigResult, ErrorObject> {
        if crate::questions::is_questions(&self.project.id)
            && !matches!(key.as_str(), "model" | "effort")
        {
            return Err(ErrorObject::unsupported(&key));
        }
        // The server's own setting: never passed to the driver.
        if key == "auto_push" {
            return self.set_auto_push(value).await;
        }
        let mut config = self.session.config.clone();
        if !config.set(&key, value.clone()) {
            return Err(ErrorObject::invalid_param(
                "value",
                format!("`{key}` takes a string"),
            ));
        }
        // A configuration change may restart the harness (see revert).
        self.driver_follows_trust("change the configuration")
            .await?;
        self.ensure_driver().await?;
        let timeout = self.timeout();
        let effect = match self.driver.as_mut() {
            Some(l) => timed(timeout, l.session.set_config(&key, value)).await,
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        let effect = match effect {
            Ok(e) => e,
            Err(e) => {
                if matches!(e, DriverError::Crashed { .. }) {
                    self.on_fatal(e.clone()).await;
                }
                return Err(driver_error(&e));
            }
        };
        let mut batch = self.batch();
        self.add_patch(
            &mut batch,
            SessionPatch {
                config: Some(config),
                ..SessionPatch::default()
            },
        );
        self.commit(batch).await?;
        let restart = !matches!(effect, ConfigEffect::Immediate | ConfigEffect::NextTurn);
        // Reopening a driver that cannot resume would lose the conversation;
        // such a change applies the next time the session reopens.
        if restart && self.session.capabilities.resume {
            if self.turn.is_none() {
                self.reopen_driver().await?;
            } else {
                self.restart_pending = true;
            }
        }
        Ok(SessionSetConfigResult {
            effect,
            config: self.session.config.clone(),
        })
    }

    pub(super) async fn auto_archive(&mut self, cutoff: Timestamp) -> Result<(), ErrorObject> {
        if self.turn.is_none()
            && self.requests.is_empty()
            && self.items.is_empty()
            && maintenance::stale(&SessionSummary::from(&self.session), cutoff)
            && !self.project.git
        {
            self.commit(maintenance::archive_batch(&self.sid, self.shared.now()))
                .await?;
        }
        Ok(())
    }

    /// A workflow may have spent minutes in a queue or running checks.
    /// Only archive the unchanged session whose event started this job.
    pub(super) async fn workflow_archive(&mut self, seq: u64) -> Result<(), ErrorObject> {
        if self.session.last_seq != seq
            || self.turn.is_some()
            || !self.requests.is_empty()
            || !self.items.is_empty()
        {
            return Err(ErrorObject::conflict(
                "session changed or busy, skipped archive",
            ));
        }
        if !self.session.archived {
            self.update(None, Some(true)).await?;
        }
        Ok(())
    }

    pub(super) async fn update(
        &mut self,
        title: Option<String>,
        archived: Option<bool>,
    ) -> Result<SessionUpdateResult, ErrorObject> {
        if title.is_some() {
            self.title_set_by_person();
        }
        if title.is_some() || archived.is_some() {
            let mut batch = self.batch();
            self.add_patch(
                &mut batch,
                SessionPatch {
                    title,
                    archived,
                    ..SessionPatch::default()
                },
            );
            self.commit(batch).await?;
        }
        Ok(SessionUpdateResult {
            session: self.session.clone(),
        })
    }

    pub(super) async fn delete(&mut self) -> Result<(), ErrorObject> {
        // Closing ends a running turn the way an interrupt would.
        if let Some(l) = self.driver.take() {
            l.close(self.timeout()).await;
        }
        let sid = self.sid.clone();
        let deleted = self
            .shared
            .db
            .rpc(move |s| async move { s.delete_session(sid).await })
            .await?;
        if let Some(access) = self.access_store() {
            access.forget(&self.sid);
        }
        let ws = self.shared.services.workspace.clone();
        self.forget_checkpoints().await;
        // A worktree holding uncommitted work is kept (and logged).
        if let Workspace::Worktree(_) = &self.session.workspace
            && let Err(e) = ws
                .remove_worktree(&self.project, &self.session.workspace, false)
                .await
        {
            tracing::warn!(error = %e, "removing the session's worktree failed");
        }
        let summary = deleted.unwrap_or_else(|| SessionSummary::from(&self.session));
        self.shared
            .feed
            .publish(EventPayload::SessionDeleted(SessionDeletedData {
                session: summary,
            }));
        self.shared.memory.remove(&self.sid);
        if let Err(e) = self
            .shared
            .bindings
            .unbind(&self.shared.db, &self.sid)
            .await
        {
            tracing::warn!(error = %e.message, "forgetting a deleted session's project binding");
        }
        memory::lock(&self.notes).pending_notices.clear();
        // A turn still running may have changed the project's files; the
        // session is gone, so only the project's trust is settled.
        if let Some(mut rt) = self.turn.take() {
            let _ = self.settle_config(rt.config.take()).await;
        }
        self.forget_project_baseline().await;
        self.requests.clear();
        self.stop = true;
        Ok(())
    }

    pub(super) async fn forget_checkpoints(&mut self) {
        let root = crate::services::WorkspaceCtx {
            project: self.project.clone(),
            session_id: Some(self.sid.clone()),
            path: self.project.root.clone(),
        };
        if !crate::questions::is_questions(&self.project.id)
            && let Err(e) = self.shared.services.workspace.forget_session(&root).await
        {
            tracing::warn!(error = %e, "deleting the session's checkpoints failed");
        }
    }

    pub(super) async fn forget_project_baseline(&mut self) {
        self.shared
            .projects
            .watch()
            .forget_session(&self.project.id, &self.sid);
        if let Err(e) = self
            .shared
            .turn_digests
            .forget_settled(&self.shared.db, &self.project.id, &self.sid)
            .await
        {
            tracing::warn!(error = %e.message, "forgetting a session's configuration digest failed");
        }
    }
}
