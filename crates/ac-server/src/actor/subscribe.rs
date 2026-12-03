//! `session/subscribe` (protocol.md section 8) and `session/item`.
//!
//! The actor answers a subscribe itself, so the response and the start of
//! the live stream are atomic: the actor is the only writer of its session,
//! so the store's `last_seq` is the actor's, the response is queued on the
//! connection before any later event, and every event after it has
//! `seq > last_seq`.
//!
//! Sizing: the response stays under `MAX_MESSAGE_BYTES` (or the client's
//! smaller `window.max_bytes`). `in_flight` items are fitted first; the
//! rest of the budget goes to the replay or snapshot. A replay that does not
//! fit becomes a snapshot; a snapshot shrinks by items (its oldest turn may
//! be partial) and always leaves out image data.

use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::model::Item;
use ac_protocol::sync::{SessionReplay, SessionSubscribeParams, SessionSubscribeResult};
use ac_protocol::{ErrorObject, ItemId, RpcId, RpcResponse};
use ac_store::{ImageData, Replay, Window};

use super::{Actor, Subscriber};
use crate::fit::{self, ENVELOPE_RESERVE, FitLimits, json_len};

impl Actor {
    /// Items in progress, fitted so that together they use at most about
    /// half of `budget`.
    fn in_flight(&self, budget: u64) -> Vec<Item> {
        let n = self.items.len().max(1) as u64;
        let share = usize::try_from(budget / 2 / n).unwrap_or(usize::MAX);
        let base = self.fit_limits();
        let limits = FitLimits {
            tool: base.tool.min(share / 2).max(1024),
            text: base.text.min(share).max(1024),
        };
        let mut items: Vec<Item> = self
            .items
            .values()
            .map(|i| {
                let mut i = fit::for_wire(i, limits);
                // Bounds the whole item, not only each text or block.
                fit::fit_to(&mut i, limits, share as u64);
                i
            })
            .collect();
        items.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        items
    }

    async fn build_subscribe(
        &mut self,
        params: &SessionSubscribeParams,
    ) -> Result<SessionSubscribeResult, ErrorObject> {
        let window = params.window.clone().unwrap_or_default();
        let max = window
            .max_bytes
            .unwrap_or(MAX_MESSAGE_BYTES as u64)
            .min(MAX_MESSAGE_BYTES as u64);
        let room = max.saturating_sub(ENVELOPE_RESERVE).max(1024);
        let in_flight = self.in_flight(room);
        let mut budget = room.saturating_sub(json_len(&in_flight));
        if let Some(after) = params.after_seq {
            let sid = self.sid.clone();
            let replay = self
                .shared
                .db
                .rpc(move |s| async move { s.events_after(sid, after, budget).await })
                .await?;
            if let Replay::Events {
                events, last_seq, ..
            } = replay
            {
                let r = SessionSubscribeResult::Replay(SessionReplay {
                    events,
                    in_flight: in_flight.clone(),
                    last_seq,
                });
                if json_len(&r) + ENVELOPE_RESERVE <= max {
                    return Ok(r);
                }
            }
        }
        let turns = window
            .turns
            .unwrap_or(ac_store::history::DEFAULT_WINDOW_TURNS);
        loop {
            let sid = self.sid.clone();
            let w = Window {
                turns,
                max_bytes: budget,
                images: ImageData::Omit,
            };
            let data = self
                .shared
                .db
                .rpc(move |s| async move { s.snapshot(sid, w).await })
                .await?;
            let r =
                SessionSubscribeResult::Snapshot(Box::new(data.into_snapshot(in_flight.clone())));
            if json_len(&r) + ENVELOPE_RESERVE <= max || budget < 2048 {
                return Ok(r);
            }
            budget /= 2;
        }
    }

    pub(super) async fn subscribe(
        &mut self,
        sub: Subscriber,
        rpc_id: RpcId,
        params: SessionSubscribeParams,
    ) {
        let response = match self.build_subscribe(&params).await {
            Ok(result) => match serde_json::to_value(&result) {
                Ok(v) => {
                    sub.outbound.reset_session(&self.sid);
                    self.subscribers.insert(sub.conn, sub.outbound.clone());
                    RpcResponse::success(rpc_id, v)
                }
                Err(e) => RpcResponse::error(
                    Some(rpc_id),
                    ErrorObject::internal(format!("cannot encode the snapshot: {e}")),
                ),
            },
            Err(e) => RpcResponse::error(Some(rpc_id), e),
        };
        sub.outbound.push_response(response);
    }

    /// One item in full: the in-progress copy when it is still running.
    pub(super) async fn get_item(&mut self, item_id: ItemId) -> Result<Item, ErrorObject> {
        if let Some(i) = self.items.values().find(|i| i.id == item_id) {
            return Ok(i.clone());
        }
        let sid = self.sid.clone();
        self.shared
            .db
            .rpc(move |s| async move { s.session_item(sid, item_id).await })
            .await
    }
}
