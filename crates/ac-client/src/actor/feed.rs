//! The server feed: one wire subscription (`server/subscribe`) shared by
//! every [`crate::ServerFeed`] handle, restored after reconnects and retried
//! with backoff when restoring it fails with an error that may pass.

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::MachineStatus;
use ac_protocol::{ErrorObject, SessionId};
use serde_json::Value;
use tokio::time::Instant;

use super::state::State;
use super::sub::{Phase, is_permanent};
use crate::command::SubscribeReply;
use crate::error::CallError;
use crate::queue::{Push, QueueTx};
use crate::subscription::ServerFeedUpdate;

type FeedTx = QueueTx<ServerFeedUpdate>;

/// The wire state of the server feed.
#[derive(Default)]
pub(super) struct ServerFeedState {
    subscribers: Vec<(u64, FeedTx)>,
    waiting: Vec<(u64, FeedTx, SubscribeReply)>,
    /// `Some(call)` while `server/subscribe` is in flight.
    pub(super) pending: Option<i64>,
    live: bool,
    /// When to retry a failed resubscribe.
    pub(super) retry_at: Option<Instant>,
    /// Consecutive failed resubscribes.
    retries: u32,
}

impl ServerFeedState {
    /// True when some handle wants the feed.
    pub(super) fn wanted(&self) -> bool {
        !self.subscribers.is_empty() || !self.waiting.is_empty()
    }

    pub(super) fn on_disconnected(&mut self) {
        self.pending = None;
        self.live = false;
        self.retry_at = None;
    }

    pub(super) fn shut_down(&mut self, err: &CallError) {
        for (_, _, reply) in std::mem::take(&mut self.waiting) {
            let _ = reply.send(Err(err.clone()));
        }
        for (_, tx) in std::mem::take(&mut self.subscribers) {
            tx.push_last(ServerFeedUpdate::Ended(err.clone()));
        }
    }

    /// Delivers an update to every handle, dropping the ones that are gone.
    fn broadcast(&mut self, update: &ServerFeedUpdate) {
        let live = self.live;
        self.subscribers
            .retain(|(_, tx)| deliver(tx, update.clone(), live));
    }
}

/// Queues an update for one handle, applying the overflow policy documented
/// on [`crate::ServerFeed`]. False when the handle is gone.
fn deliver(tx: &FeedTx, update: ServerFeedUpdate, live: bool) -> bool {
    match tx.push(update) {
        Push::Queued => true,
        Push::Closed => false,
        Push::Full => {
            let dropped = tx.clear() + 1;
            tracing::debug!(dropped, "server feed consumer fell behind");
            let _ = tx.push(ServerFeedUpdate::Lagged { dropped });
            // While the feed is down the handle gets `Subscribed` once it
            // is back, like every other.
            if live {
                let _ = tx.push(ServerFeedUpdate::Subscribed);
            }
            !tx.is_closed()
        }
    }
}

impl State {
    /// A handle joins the feed.
    pub(super) fn join_server(&mut self, token: u64, tx: FeedTx, reply: SubscribeReply) {
        if self.server.live {
            let _ = tx.push(ServerFeedUpdate::Subscribed);
            self.server.subscribers.push((token, tx));
            let _ = reply.send(Ok(()));
        } else {
            self.server.waiting.push((token, tx, reply));
            self.subscribe_server();
        }
    }

    /// A handle leaves the feed; the last one out unsubscribes.
    pub(super) fn leave_server(&mut self, token: u64) {
        let feed = &mut self.server;
        feed.subscribers.retain(|(t, _)| *t != token);
        feed.waiting.retain(|(t, _, _)| *t != token);
        if !feed.wanted() && (feed.live || feed.pending.is_some() || feed.retry_at.is_some()) {
            let was_up = feed.live || feed.pending.is_some();
            feed.live = false;
            feed.pending = None;
            feed.retry_at = None;
            feed.retries = 0;
            if was_up {
                self.unsubscribe_server();
            }
        }
    }

    pub(super) fn on_server_event(&mut self, ev: Box<Event>) {
        if let EventPayload::MachineChanged(d) = &ev.payload
            && (d.removed || d.machine.status == MachineStatus::Connected)
        {
            self.machine_changed(d.machine.id.as_str());
        }
        self.server.broadcast(&ServerFeedUpdate::Event(ev));
    }

    /// A computer the server relays is back or was removed: every session
    /// waiting for it (its resubscribe failed with `unavailable`)
    /// resubscribes now instead of at its fallback time. A removed one's
    /// sessions then fail for good, which ends them.
    fn machine_changed(&mut self, machine_id: &str) {
        let waiting: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|(_, s)| {
                matches!(&s.phase, Phase::Retrying { machine: Some(m), .. } if m == machine_id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            tracing::debug!(machine_id, "its computer is back; resubscribing");
            self.subscribe_session(&id);
        }
    }

    pub(super) fn on_server_subscribed(&mut self, id: i64, outcome: Result<Value, ErrorObject>) {
        if self.server.pending != Some(id) {
            return;
        }
        self.server.pending = None;
        let feed = &mut self.server;
        match outcome {
            Ok(_) => {
                feed.live = true;
                feed.retries = 0;
                for (token, tx, reply) in std::mem::take(&mut feed.waiting) {
                    let _ = reply.send(Ok(()));
                    feed.subscribers.push((token, tx));
                }
                feed.broadcast(&ServerFeedUpdate::Subscribed);
            }
            Err(e) => {
                let e = CallError::Rpc(e);
                // Handles joining now hear of the failure at once.
                for (_, _, reply) in std::mem::take(&mut feed.waiting) {
                    let _ = reply.send(Err(e.clone()));
                }
                if feed.subscribers.is_empty() {
                    return;
                }
                feed.retries += 1;
                if is_permanent(&e) || !self.backoff.allows(feed.retries) {
                    feed.retries = 0;
                    for (_, tx) in std::mem::take(&mut feed.subscribers) {
                        tx.push_last(ServerFeedUpdate::Ended(e.clone()));
                    }
                    return;
                }
                let retry_in = self.backoff.delay(feed.retries);
                tracing::debug!(error = %e, ?retry_in, "server/subscribe failed; retrying");
                feed.retry_at = Some(Instant::now() + retry_in);
                feed.broadcast(&ServerFeedUpdate::Resyncing { error: e, retry_in });
            }
        }
    }
}
