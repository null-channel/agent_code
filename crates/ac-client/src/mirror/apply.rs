//! Applying one event payload to the mirror.

use ac_protocol::events::EventPayload;
use ac_protocol::model::{CheckpointPosition, Item, TurnCheckpoint};

use super::{Applied, SessionMirror, SyncState};

impl SessionMirror {
    pub(super) fn apply_payload(&mut self, payload: &EventPayload) -> Applied {
        match payload {
            EventPayload::SessionUpdated(patch) => match &mut self.session {
                Some(s) => {
                    s.apply_patch(patch);
                    Applied::Changed
                }
                None => Applied::Unchanged,
            },
            EventPayload::TurnStarted(d) => {
                self.upsert_turn(d.turn.clone());
                Applied::Changed
            }
            EventPayload::TurnCompleted(d) => {
                self.upsert_turn(d.turn.clone());
                Applied::Changed
            }
            EventPayload::TurnsRewound(d) => {
                let mut changed = Applied::Unchanged;
                for turn in self.turns.iter_mut().filter(|t| d.turn_ids.contains(&t.id)) {
                    turn.rewound_at = Some(d.rewound_at);
                    changed = Applied::Changed;
                }
                changed
            }
            EventPayload::ItemStarted(d) => {
                if self
                    .items
                    .get(&d.item.id)
                    .is_some_and(|i| i.status.is_final())
                {
                    return Applied::Unchanged;
                }
                self.upsert_item(d.item.clone());
                Applied::Changed
            }
            EventPayload::ItemCompleted(d) => {
                self.upsert_item(d.item.clone());
                Applied::Changed
            }
            EventPayload::ItemDelta(d) => {
                self.with_open_item(&d.item_id, |item| item.apply_delta(&d.channel, &d.text))
            }
            EventPayload::ItemUpdated(d) => {
                self.with_open_item(&d.item_id, |item| item.apply_patch(&d.patch))
            }
            EventPayload::RequestOpened(d) => {
                self.upsert_request(d.request.clone());
                Applied::Changed
            }
            EventPayload::RequestResolved(d) => {
                self.upsert_request(d.request.clone());
                Applied::Changed
            }
            EventPayload::UsageUpdated(d) => {
                match self.turns.iter_mut().find(|t| t.id == d.turn_id) {
                    Some(turn) => {
                        turn.usage = d.usage.clone();
                        Applied::Changed
                    }
                    None => Applied::Unchanged,
                }
            }
            EventPayload::RateLimitUpdated(d) => match &mut self.session {
                Some(s) => {
                    s.rate_limit = Some(d.info.clone());
                    Applied::Changed
                }
                None => Applied::Unchanged,
            },
            EventPayload::CheckpointCreated(d) => {
                let Some(turn) = self.turns.iter_mut().find(|t| t.id == d.turn_id) else {
                    return Applied::Unchanged;
                };
                let cp = turn.checkpoint.get_or_insert_with(TurnCheckpoint::default);
                match d.position {
                    CheckpointPosition::Before => cp.before = Some(d.checkpoint.clone()),
                    CheckpointPosition::After => cp.after = Some(d.checkpoint.clone()),
                    CheckpointPosition::Unknown(_) => return Applied::Unchanged,
                }
                Applied::Changed
            }
            EventPayload::SyncLost(_) => {
                self.sync = SyncState::Lost;
                Applied::NeedsResync
            }
            // Nothing the mirror holds changes: where the work stands
            // against the remote is asked for with `workspace/status`.
            EventPayload::WorkspacePushed(_) => Applied::Unchanged,
            EventPayload::SessionCreated(_)
            | EventPayload::SessionChanged(_)
            | EventPayload::SessionDeleted(_)
            | EventPayload::AgentChanged(_)
            | EventPayload::ProjectChanged(_)
            | EventPayload::MachineChanged(_) => Applied::WrongSession,
            EventPayload::Unknown(_) => Applied::Skipped,
        }
    }

    /// Runs `f` on a held item that is still in progress.
    fn with_open_item(
        &mut self,
        id: &ac_protocol::ItemId,
        f: impl FnOnce(&mut Item) -> bool,
    ) -> Applied {
        match self.items.get_mut(id) {
            Some(item) if !item.status.is_final() => {
                if f(item) {
                    Applied::Changed
                } else {
                    Applied::Unchanged
                }
            }
            _ => Applied::Unchanged,
        }
    }
}
