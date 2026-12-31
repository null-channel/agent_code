//! Commit, then publish: the only way session state changes.

use ac_protocol::ErrorObject;
use ac_protocol::events::{
    Event, EventPayload, ItemCompletedData, ItemStartedData, SessionChangedData,
};
use ac_protocol::model::{Item, SessionPatch, SessionStatus, SessionSummary};
use ac_store::SessionBatch;

use super::Actor;
use super::answer::Deferred;
use crate::conn::outbound::Pushed;
use crate::fit::{self, FitLimits};

impl Actor {
    pub(super) fn fit_limits(&self) -> FitLimits {
        let l = &self.shared.config.limits;
        FitLimits {
            tool: l.tool_content_bytes,
            text: l.item_text_bytes,
        }
    }

    /// An empty batch for this session.
    pub(super) fn batch(&self) -> SessionBatch {
        SessionBatch::new(self.sid.clone())
    }

    /// Commits a batch, refreshes the in-memory session from what was
    /// stored, then publishes the committed events in order.
    pub(super) async fn commit(&mut self, batch: SessionBatch) -> Result<(), ErrorObject> {
        if batch.is_empty() {
            return Ok(());
        }
        #[cfg(server_profiling)]
        let _timer = crate::profile::COMMIT.start();
        let before = SessionSummary::from(&self.session);
        let committed = match self
            .shared
            .db
            .rpc(move |s| async move { s.commit(batch).await })
            .await
        {
            Ok(c) => c,
            Err(e) => {
                // Memory was changed for this batch; take the store's word.
                self.reload().await;
                return Err(e);
            }
        };
        self.session = committed.session;
        if before.project_id != self.session.project_id {
            // CONTRACT: SessionPatch cannot change project_id or detach old
            // checkpoints. Keep subscribers before the move's sequence number
            // so they get the same fresh snapshot as reconnecting clients.
            self.publish_ephemeral(EventPayload::SyncLost(ac_protocol::events::SyncLostData {
                reason: Some("session moved to another project".into()),
            }));
        } else {
            for e in &committed.events {
                self.publish(e);
            }
        }
        let after = SessionSummary::from(&self.session);
        if before.project_id != after.project_id
            || before.title != after.title
            || before.status != after.status
            || before.archived != after.archived
            || before.workspace != after.workspace
        {
            self.publish_feed(EventPayload::SessionChanged(SessionChangedData {
                session: after,
            }));
        }
        Ok(())
    }

    /// Commits a batch, logging a failure instead of returning it (for
    /// changes driven by driver events, which have no caller to answer).
    pub(super) async fn commit_logged(&mut self, batch: SessionBatch) {
        if let Err(e) = self.commit(batch).await {
            tracing::error!(session = %self.sid, error = %e, "commit failed");
        }
    }

    /// Sends an event to every subscriber, dropping those that lost sync or
    /// went away. While a command runs the event is held until the command
    /// is answered (see [`super::answer`]).
    pub(super) fn publish(&mut self, e: &Event) {
        if let Some(d) = self.deferred.as_mut() {
            d.push(Deferred::Session(e.clone()));
            return;
        }
        #[cfg(server_profiling)]
        let _timer = crate::profile::PUBLISH.start();
        self.shared.feed.hooks.dispatch(e, Some(&self.session));
        self.subscribers
            .retain(|_, out| out.push_session_event(e) == Pushed::Queued);
    }

    /// Publishes an ephemeral session event.
    pub(super) fn publish_ephemeral(&mut self, payload: EventPayload) {
        let e = Event::ephemeral(self.sid.clone(), self.shared.now(), payload);
        self.publish(&e);
    }

    /// The status the session should have now.
    pub(super) fn desired_status(&self) -> SessionStatus {
        if !self.requests.is_empty() {
            SessionStatus::Waiting
        } else if self.turn.is_some() {
            SessionStatus::Running
        } else if self.error.is_some() {
            SessionStatus::Error
        } else {
            SessionStatus::Idle
        }
    }

    /// Adds a session patch and its `session.updated` event to a batch.
    pub(super) fn add_patch(&self, batch: &mut SessionBatch, mut patch: SessionPatch) {
        patch.updated_at = Some(self.shared.now());
        batch.patch_session(patch.clone());
        batch.append_event_at(self.shared.now(), EventPayload::SessionUpdated(patch));
    }

    /// Adds a status change to a batch when the status should change.
    pub(super) fn add_status(&self, batch: &mut SessionBatch) {
        self.add_status_with(batch, SessionPatch::default());
    }

    /// Adds `patch` with the status change, if any, as one patch (one
    /// `session.updated`); adds nothing when both are empty.
    pub(super) fn add_status_with(&self, batch: &mut SessionBatch, mut patch: SessionPatch) {
        let status = self.desired_status();
        if status != self.session.status {
            patch.error = (status == SessionStatus::Error)
                .then(|| self.error.clone())
                .flatten();
            patch.status = Some(status);
        }
        if patch != SessionPatch::default() {
            self.add_patch(batch, patch);
        }
    }

    /// Adds `item.started` for an item (stored as given, sent fitted and
    /// without image data).
    pub(super) fn add_item_started(&self, batch: &mut SessionBatch, item: &Item) {
        batch.put_item(item.clone());
        batch.append_event_at(
            self.shared.now(),
            EventPayload::ItemStarted(ItemStartedData {
                item: fit::for_wire(item, self.fit_limits()),
            }),
        );
    }

    /// Adds `item.completed` for an item.
    pub(super) fn add_item_completed(&self, batch: &mut SessionBatch, item: &Item) {
        batch.put_item(item.clone());
        batch.append_event_at(
            self.shared.now(),
            EventPayload::ItemCompleted(ItemCompletedData {
                item: fit::for_wire(item, self.fit_limits()),
            }),
        );
    }
}
