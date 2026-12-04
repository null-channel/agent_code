//! Automatic session titles (sessions-and-projects.md section 2): the
//! provisional title from a prompt, the agent's title, and its `title`
//! usage row. The rules themselves are in [`super::title`].
//!
//! Whether the title is provisional is kept in memory only: it is while
//! the session's title is exactly the string the server derived. A rename
//! ends it; so does unloading the actor (the title then counts as a
//! person's, which is accepted).

use ac_driver_api::protocol::SessionTitleEvent;
use ac_protocol::Timestamp;
use ac_protocol::methods::UsagePurpose;
use ac_protocol::model::{ContentBlock, SessionPatch};
use ac_store::UsageTotals;
use ac_usage::{Measured, RowContext, TurnUsageInput};

use super::Actor;
use super::title::{provisional_title, tidy_agent_title};

/// What the actor remembers about automatic titles.
#[derive(Debug, Default)]
pub(crate) struct Naming {
    /// The title the server derived from a prompt, while it may still be
    /// the session's title.
    provisional: Option<String>,
    /// The agent has sent its title (only the first counts).
    agent_titled: bool,
}

impl Actor {
    /// True while the session's title is the one the server derived.
    pub(super) fn title_is_provisional(&self) -> bool {
        self.naming.provisional.is_some() && self.naming.provisional == self.session.title
    }

    /// The title to open a driver session with: the session's, unless it is
    /// absent or only provisional (the driver may still name the session).
    pub(super) fn title_for_driver(&self) -> Option<String> {
        if self.title_is_provisional() {
            None
        } else {
            self.session.title.clone()
        }
    }

    /// The provisional title for a turn starting with `input`: `None` when
    /// the session has a title or the prompt has no text. Remember it with
    /// [`Actor::provisional_committed`] once committed.
    pub(super) fn provisional_for(&self, input: &[ContentBlock]) -> Option<String> {
        if self.session.title.is_some() {
            return None;
        }
        provisional_title(input)
    }

    /// The provisional title `title` is now the session's.
    pub(super) fn provisional_committed(&mut self, title: Option<String>) {
        if title.is_some() {
            self.naming.provisional = title;
        }
    }

    /// A person set the title (`session/update`): it is theirs now.
    pub(super) fn title_set_by_person(&mut self) {
        self.naming.provisional = None;
    }

    /// The driver's `session_title`: uses the tidied title when the session
    /// has none or only the provisional one, and records what making it
    /// cost as a `title` usage row whether or not the title was used. Only
    /// the first such event counts, for the title and for the row: a driver
    /// names a session once, so a second event is a fault of the driver's,
    /// and it must not be able to add rows without end.
    pub(super) async fn on_session_title(&mut self, ev: SessionTitleEvent) {
        let first = !self.naming.agent_titled;
        self.naming.agent_titled = true;
        let open = self.session.title.is_none() || self.title_is_provisional();
        let title = if first && open {
            tidy_agent_title(&ev.title).filter(|t| self.session.title.as_ref() != Some(t))
        } else {
            if !first {
                tracing::debug!(session = %self.sid, "a second session title; ignored");
            }
            None
        };
        if first {
            // Whatever came of it, the agent has had its say.
            self.naming.provisional = None;
        }
        let mut batch = self.batch();
        let mut patch = SessionPatch {
            title,
            ..SessionPatch::default()
        };
        if let Some(usage) = ev.usage.filter(|_| first) {
            let started_at = self.shared.now();
            // The model the usage names; else, as for a turn, the session's.
            let model = if usage.models.is_empty() {
                self.session.config.model.clone()
            } else {
                None
            };
            let row = self.shared.services.usage.finalize_turn(TurnUsageInput {
                context: RowContext {
                    turn_id: None,
                    session_id: self.sid.clone(),
                    project_id: self.session.project_id.clone(),
                    agent_id: self.session.agent_id.clone(),
                    driver: self.driver_kind(),
                    purpose: UsagePurpose::Title,
                    started_at,
                },
                model,
                billing: self.billing(),
                reported: Some(usage),
                measured: Measured::default(),
            });
            let mut totals = UsageTotals::new();
            if let Some(epoch) = Timestamp::from_unix_millis(0) {
                totals.add(&self.session.usage, epoch);
            }
            totals.add(&row.usage, started_at);
            batch.insert_usage(row);
            patch.usage = Some(totals.total());
        }
        if patch.title.is_some() || patch.usage.is_some() {
            self.add_patch(&mut batch, patch);
        }
        self.commit_logged(batch).await;
    }
}
