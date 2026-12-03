//! Driver item events: started, delta, updated, completed.
//!
//! Item ids from the driver are mapped to server ids. Items in progress are
//! stored when they start (so a crash can cancel them) and kept in memory;
//! deltas and updates change the in-memory copy only and go out as
//! ephemeral events. The final item is stored, shortened where oversized,
//! when it completes.

use ac_driver_api::protocol::{DriverItem, ItemDeltaEvent, ItemUpdatedEvent};
use ac_protocol::events::{EventPayload, ItemDeltaData, ItemUpdatedData};
use ac_protocol::model::{Item, ItemBody, ItemPatch, ItemStatus, merge_driver_body};
use ac_protocol::{ItemId, Timestamp, TurnId};

use super::Actor;
use crate::fit::{self, MAX_DELTA_BYTES};

impl Actor {
    /// The turn a driver item belongs to: the running turn, else the most
    /// recent turn that has not been rewound.
    pub(super) fn item_turn(&self) -> Option<TurnId> {
        self.turn
            .as_ref()
            .map(|t| t.turn.id.clone())
            .or_else(|| self.last_turn.clone())
    }

    fn new_item(&mut self, d: DriverItem, turn_id: TurnId) -> Item {
        let id = ItemId::generate();
        self.item_ids.insert(d.id.clone(), id.clone());
        if matches!(d.body, ItemBody::ToolCall(_))
            && let Some(t) = self.turn.as_mut()
            && t.turn.id == turn_id
        {
            t.tool_calls += 1;
        }
        Item {
            id,
            turn_id,
            parent_id: d.parent_id.and_then(|p| self.item_ids.get(&p).cloned()),
            status: d.status,
            created_at: Timestamp::now(),
            completed_at: None,
            body: d.body,
        }
    }

    pub(super) async fn on_item_started(&mut self, mut d: DriverItem, turn_id: TurnId) {
        if matches!(d.body, ItemBody::UserMessage(_)) {
            tracing::warn!(session = %self.sid, "driver sent a user_message item; ignored");
            return;
        }
        if self.item_ids.contains_key(&d.id) {
            tracing::warn!(session = %self.sid, item = %d.id, "driver restarted an item; ignored");
            return;
        }
        if d.status.is_final() {
            d.status = ItemStatus::InProgress;
        }
        let key = d.id.clone();
        let item = self.new_item(d, turn_id);
        let mut stored = item.clone();
        fit::fit_body(&mut stored.body, self.fit_limits());
        let mut batch = self.batch();
        self.add_item_started(&mut batch, &stored);
        self.items.insert(key, item);
        self.commit_logged(batch).await;
    }

    pub(super) fn on_item_delta(&mut self, d: ItemDeltaEvent) {
        let Some(item) = self.items.get_mut(&d.item_id) else {
            tracing::debug!(item = %d.item_id, "delta for an item not in progress; ignored");
            return;
        };
        if !item.apply_delta(&d.channel, &d.text) {
            tracing::debug!(item = %d.item_id, "delta does not fit the item; ignored");
            return;
        }
        let item_id = item.id.clone();
        for piece in fit::split_text(&d.text, MAX_DELTA_BYTES) {
            self.publish_ephemeral(EventPayload::ItemDelta(ItemDeltaData {
                item_id: item_id.clone(),
                channel: d.channel.clone(),
                text: piece.to_owned(),
            }));
        }
    }

    pub(super) fn on_item_updated(&mut self, mut d: ItemUpdatedEvent) {
        let limits = self.fit_limits();
        let Some(item) = self.items.get_mut(&d.item_id) else {
            tracing::debug!(item = %d.item_id, "update for an item not in progress; ignored");
            return;
        };
        // A final status arrives only with `item_completed`.
        if d.patch.status.as_ref().is_some_and(ItemStatus::is_final) {
            d.patch.status = None;
        }
        if !item.merge_driver_patch(&d.patch) {
            tracing::debug!(item = %d.item_id, "update of another kind; ignored");
            return;
        }
        let body = d.patch.body.is_some().then(|| {
            let mut body = item.body.clone();
            fit::fit_body(&mut body, limits);
            body
        });
        let data = ItemUpdatedData {
            item_id: item.id.clone(),
            patch: ItemPatch {
                status: d.patch.status,
                body,
            },
        };
        self.publish_ephemeral(EventPayload::ItemUpdated(data));
    }

    pub(super) async fn on_item_completed(&mut self, mut d: DriverItem, turn_id: TurnId) {
        if matches!(d.body, ItemBody::UserMessage(_)) {
            tracing::warn!(session = %self.sid, "driver sent a user_message item; ignored");
            return;
        }
        d.normalize_completed();
        let now = Timestamp::now();
        let mut batch = self.batch();
        let item = match self.items.remove(&d.id) {
            Some(mut item) => {
                if item.body.tag() == d.body.tag() {
                    item.body = merge_driver_body(&item.body, d.body);
                }
                item.status = d.status;
                item
            }
            None if self.item_ids.contains_key(&d.id) => {
                tracing::warn!(item = %d.id, "driver completed an item twice; ignored");
                return;
            }
            None => {
                let item = self.new_item(d, turn_id);
                let mut started = item.clone();
                started.status = ItemStatus::InProgress;
                fit::fit_body(&mut started.body, self.fit_limits());
                self.add_item_started(&mut batch, &started);
                item
            }
        };
        let mut item = item;
        item.completed_at = Some(now);
        fit::fit_body(&mut item.body, self.fit_limits());
        self.add_item_completed(&mut batch, &item);
        self.commit_logged(batch).await;
    }
}
