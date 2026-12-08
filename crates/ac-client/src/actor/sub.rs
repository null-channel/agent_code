//! A tracked session subscription: where it stands on the connection and
//! how updates reach its consumer.

use ac_protocol::ErrorCode;
use ac_protocol::sync::SubscribeWindow;
use tokio::time::Instant;

use super::routing::Incoming;
use crate::command::SubscribeReply;
use crate::error::CallError;
use crate::queue::{Push, QueueTx};
use crate::subscription::{Resync, SessionUpdate};

/// Where a session subscription stands on the current connection.
pub(super) enum Phase {
    /// Not connected; resubscribes on the next connection.
    Idle,
    /// `session/subscribe` is in flight. Durable events for the session that
    /// arrive meanwhile are held and filtered against its result; ephemeral
    /// ones are covered by the result and dropped.
    Subscribing {
        call: i64,
        held: Vec<Incoming>,
        /// More events arrived than may be held; the held ones were dropped
        /// and the session subscribes again once the result is in.
        overflowed: bool,
    },
    /// Subscribed; events flow.
    Live,
    /// A resubscribe failed with an error that may pass; the next one
    /// starts at `at`.
    Retrying {
        at: Instant,
        /// Set when it failed with `unavailable`: the session is on this
        /// computer, which is not connected. A `machine.changed` saying it
        /// is back (or removed) resubscribes at once; `at` is only the
        /// fallback for a client that does not follow the server feed.
        machine: Option<String>,
    },
}

/// A tracked session subscription.
pub(super) struct Sub {
    pub(super) token: u64,
    pub(super) tx: QueueTx<SessionUpdate>,
    /// The last `seq` delivered (or the `after_seq` asked for).
    pub(super) last_seq: Option<u64>,
    pub(super) window: Option<SubscribeWindow>,
    pub(super) phase: Phase,
    /// The subscriber waiting for the first result.
    pub(super) first: Option<SubscribeReply>,
    /// Consecutive failed resubscribes.
    pub(super) retries: u32,
}

/// What delivering an update to a subscription did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivered {
    /// Queued, or the consumer is gone (it unsubscribes by itself).
    Done,
    /// The consumer's buffer was full: it was cleared, the consumer told,
    /// and the cursor moved back to what the consumer has taken. The caller
    /// resubscribes.
    Lagged,
}

impl Sub {
    /// Queues an update, applying the overflow policy documented on
    /// [`crate::SessionSubscription`] when the consumer has fallen behind.
    pub(super) fn deliver(&mut self, update: SessionUpdate) -> Delivered {
        match self.tx.push(update) {
            Push::Queued | Push::Closed => Delivered::Done,
            Push::Full => {
                let dropped = self.tx.clear() + 1;
                tracing::debug!(dropped, "session consumer fell behind; resubscribing");
                // The queue is empty now, so the marker fits.
                let _ = self
                    .tx
                    .push(SessionUpdate::Resyncing(Resync::Lagged { dropped }));
                self.last_seq = self.tx.cursor();
                Delivered::Lagged
            }
        }
    }
}

/// True for a subscribe error that retrying cannot heal: the session no
/// longer exists, or the token lacks the scope or is no longer valid.
pub(super) fn is_permanent(e: &CallError) -> bool {
    matches!(
        e.code(),
        Some(ErrorCode::NOT_FOUND | ErrorCode::FORBIDDEN | ErrorCode::UNAUTHENTICATED)
    )
}
