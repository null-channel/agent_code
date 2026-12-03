//! Event streams: one per session subscription, the server feed, and raw
//! notifications.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use ac_protocol::SessionId;
use ac_protocol::events::Event;
use ac_protocol::jsonrpc::RpcNotification;
use ac_protocol::sync::SessionSubscribeResult;
use futures::Stream;
use tokio::sync::mpsc;

use crate::command::Command;
use crate::error::CallError;
use crate::queue::{Advance, QueueRx};

/// One thing that happened to a subscribed session, in the order the client
/// must apply them. [`crate::SessionMirror::apply_update`] applies each.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionUpdate {
    /// The result of `session/subscribe`: the first one, or one after a
    /// reconnect, a `sync.lost` or a gap in `seq`. A snapshot replaces
    /// everything held for the session; a replay applies on top of it.
    Synced(SessionSubscribeResult),
    /// A live event. Durable events arrive in `seq` order with no gaps or
    /// repeats; the client resubscribes instead of delivering a gap.
    Event(Box<Event>),
    /// An `event` notification for this session that could not be parsed.
    /// Its `seq`, when readable, still advances the cursor.
    Skipped {
        /// The event's `seq`, when it had one.
        seq: Option<u64>,
        /// Why it could not be parsed.
        error: String,
    },
    /// The subscription is out of step and the client is restoring it: a
    /// [`SessionUpdate::Synced`] follows once it has. Nothing needs doing;
    /// a user interface may show the session as resynchronising meanwhile.
    Resyncing(Resync),
    /// The subscription ended: resubscribing failed with an error that
    /// cannot heal (the session no longer exists, or the token lacks the
    /// scope or is no longer valid), or the client stopped. No more updates
    /// follow.
    Ended(CallError),
}

/// Why a subscription is resynchronising.
#[derive(Debug, Clone, PartialEq)]
pub enum Resync {
    /// The consumer fell behind and its buffer filled: the buffered updates
    /// were dropped and the client resubscribes from the last `seq` the
    /// consumer took, so one resynchronised update replaces the backlog.
    Lagged {
        /// How many buffered updates were dropped.
        dropped: usize,
    },
    /// A resubscribe failed with an error that may pass; the client tries
    /// again after `retry_in`.
    Retrying {
        /// The error.
        error: CallError,
        /// When the next attempt starts.
        retry_in: Duration,
    },
}

impl Advance for SessionUpdate {
    fn advance(&self, cursor: &mut Option<u64>) {
        let mut forward = |seq: u64| {
            if cursor.is_none_or(|c| seq > c) {
                *cursor = Some(seq);
            }
        };
        match self {
            Self::Synced(SessionSubscribeResult::Snapshot(s)) => *cursor = Some(s.last_seq),
            Self::Synced(SessionSubscribeResult::Replay(r)) => {
                r.events.iter().filter_map(|e| e.seq).for_each(&mut forward);
                forward(r.last_seq);
            }
            Self::Event(ev) => ev.seq.into_iter().for_each(forward),
            Self::Skipped { seq, .. } => seq.iter().copied().for_each(forward),
            Self::Synced(SessionSubscribeResult::Unknown(_))
            | Self::Resyncing(_)
            | Self::Ended(_) => {}
        }
    }
}

/// Something that happened on the server feed.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerFeedUpdate {
    /// `server/subscribe` succeeded, first or after a reconnect. Server
    /// events are ephemeral, so anything sent while disconnected is lost: a
    /// client refreshes its lists (sessions, agents, projects) on this.
    Subscribed,
    /// A server-scope event.
    Event(Box<Event>),
    /// The consumer fell behind and its buffer filled: the buffered updates
    /// were dropped. A [`ServerFeedUpdate::Subscribed`] follows at once,
    /// telling the consumer to refresh its lists.
    Lagged {
        /// How many buffered updates were dropped.
        dropped: usize,
    },
    /// Subscribing again after a reconnect failed with an error that may
    /// pass; the client tries again after `retry_in`. Server events are
    /// lost meanwhile; a [`ServerFeedUpdate::Subscribed`] follows once the
    /// feed is back.
    Resyncing {
        /// The error.
        error: CallError,
        /// When the next attempt starts.
        retry_in: Duration,
    },
    /// The feed ended: resubscribing failed with an error that cannot heal
    /// (the token lacks the scope or is no longer valid), or the client
    /// stopped.
    Ended(CallError),
}

impl Advance for ServerFeedUpdate {}

impl Advance for RpcNotification {}

/// A subscription to one session. A [`Stream`] of [`SessionUpdate`]s; the
/// first is always [`SessionUpdate::Synced`]. Survives reconnects. Dropping
/// it unsubscribes.
///
/// # Buffering
///
/// Updates wait in a buffer of [`crate::ClientConfig::event_buffer`]
/// entries until read. When a consumer stops reading and the buffer fills,
/// the client drops everything buffered, delivers
/// [`SessionUpdate::Resyncing`] with [`Resync::Lagged`], and resubscribes
/// from the last `seq` the consumer took (the cursor of a mirror fed from
/// this stream), so the consumer receives one resynchronised
/// [`SessionUpdate::Synced`] instead of a backlog. Memory stays bounded
/// whatever the consumer does.
#[derive(Debug)]
pub struct SessionSubscription {
    pub(crate) session_id: SessionId,
    pub(crate) token: u64,
    pub(crate) rx: QueueRx<SessionUpdate>,
    pub(crate) cmd: mpsc::WeakUnboundedSender<Command>,
}

impl SessionSubscription {
    /// The session.
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    /// The next update; `None` once the subscription has ended.
    pub async fn next(&mut self) -> Option<SessionUpdate> {
        self.rx.recv().await
    }

    /// The next update if one is ready, without waiting.
    pub fn try_next(&mut self) -> Option<SessionUpdate> {
        self.rx.try_recv()
    }

    /// How many buffered updates were dropped because the consumer fell
    /// behind, in total.
    pub fn dropped(&self) -> u64 {
        self.rx.dropped()
    }

    /// Asks the client to resubscribe without a cursor, for a snapshot:
    /// used when the consumer's view cannot apply what it was sent.
    pub(crate) fn resync(&self) {
        if let Some(cmd) = self.cmd.upgrade() {
            let _ = cmd.send(Command::Resync {
                session_id: self.session_id.clone(),
                token: self.token,
            });
        }
    }
}

impl Stream for SessionSubscription {
    type Item = SessionUpdate;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<SessionUpdate>> {
        self.rx.poll_recv(cx)
    }
}

impl Drop for SessionSubscription {
    fn drop(&mut self) {
        if let Some(cmd) = self.cmd.upgrade() {
            let _ = cmd.send(Command::UnsubscribeSession {
                session_id: self.session_id.clone(),
                token: self.token,
            });
        }
    }
}

/// A handle on the server feed. A [`Stream`] of [`ServerFeedUpdate`]s; the
/// first is always [`ServerFeedUpdate::Subscribed`]. Survives reconnects.
/// Dropping the last one sends `server/unsubscribe`.
///
/// # Buffering
///
/// Updates wait in a buffer of [`crate::ClientConfig::event_buffer`]
/// entries until read. When a consumer stops reading and the buffer fills,
/// the client drops everything buffered and resubscribes this handle: it
/// delivers [`ServerFeedUpdate::Lagged`] and then
/// [`ServerFeedUpdate::Subscribed`], on which the consumer refreshes its
/// lists, as after a reconnect. (The wire subscription is shared by every
/// handle and stays live, so nothing is sent to the server.)
#[derive(Debug)]
pub struct ServerFeed {
    pub(crate) token: u64,
    pub(crate) rx: QueueRx<ServerFeedUpdate>,
    pub(crate) cmd: mpsc::WeakUnboundedSender<Command>,
}

impl ServerFeed {
    /// The next update; `None` once the feed has ended.
    pub async fn next(&mut self) -> Option<ServerFeedUpdate> {
        self.rx.recv().await
    }

    /// How many buffered updates were dropped because the consumer fell
    /// behind, in total.
    pub fn dropped(&self) -> u64 {
        self.rx.dropped()
    }
}

impl Stream for ServerFeed {
    type Item = ServerFeedUpdate;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<ServerFeedUpdate>> {
        self.rx.poll_recv(cx)
    }
}

impl Drop for ServerFeed {
    fn drop(&mut self) {
        if let Some(cmd) = self.cmd.upgrade() {
            let _ = cmd.send(Command::UnsubscribeServer { token: self.token });
        }
    }
}

/// Every notification the server sends, unfiltered, for a bridge that
/// forwards them. It sees `event` notifications for every session this
/// connection is subscribed to, whoever subscribed.
///
/// # Buffering
///
/// Notifications wait in a buffer of [`crate::ClientConfig::event_buffer`]
/// entries until read. When a consumer stops reading and the buffer fills,
/// the client drops everything buffered and counts it in
/// [`Notifications::dropped`]; delivery goes on with the newest. Whoever
/// reads the forwarded events detects the hole by their `seq` and
/// resubscribes, as the protocol requires of every client.
#[derive(Debug)]
pub struct Notifications {
    pub(crate) rx: QueueRx<RpcNotification>,
}

impl Notifications {
    /// The next notification; `None` once the client has stopped.
    pub async fn next(&mut self) -> Option<RpcNotification> {
        self.rx.recv().await
    }

    /// How many notifications were dropped because the consumer fell
    /// behind, in total.
    pub fn dropped(&self) -> u64 {
        self.rx.dropped()
    }
}

impl Stream for Notifications {
    type Item = RpcNotification;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<RpcNotification>> {
        self.rx.poll_recv(cx)
    }
}
