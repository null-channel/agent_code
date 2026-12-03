//! Event streams: one per session subscription, the server feed, and raw
//! notifications.

use std::pin::Pin;
use std::task::{Context, Poll};

use ac_protocol::events::Event;
use ac_protocol::jsonrpc::RpcNotification;
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::SessionId;
use futures::Stream;
use tokio::sync::mpsc;

use crate::command::Command;
use crate::error::CallError;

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
    /// The subscription ended: resubscribing failed (for example the
    /// session was deleted) or the client stopped. No more updates follow.
    Ended(CallError),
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
    /// The feed ended: resubscribing failed or the client stopped.
    Ended(CallError),
}

/// A subscription to one session. A [`Stream`] of [`SessionUpdate`]s; the
/// first is always [`SessionUpdate::Synced`]. Survives reconnects. Dropping
/// it unsubscribes.
#[derive(Debug)]
pub struct SessionSubscription {
    pub(crate) session_id: SessionId,
    pub(crate) token: u64,
    pub(crate) rx: mpsc::UnboundedReceiver<SessionUpdate>,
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
        self.rx.try_recv().ok()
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
#[derive(Debug)]
pub struct ServerFeed {
    pub(crate) token: u64,
    pub(crate) rx: mpsc::UnboundedReceiver<ServerFeedUpdate>,
    pub(crate) cmd: mpsc::WeakUnboundedSender<Command>,
}

impl ServerFeed {
    /// The next update; `None` once the feed has ended.
    pub async fn next(&mut self) -> Option<ServerFeedUpdate> {
        self.rx.recv().await
    }
}

impl Stream for ServerFeed {
    type Item = ServerFeedUpdate;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<ServerFeedUpdate>> {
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
#[derive(Debug)]
pub struct Notifications {
    pub(crate) rx: mpsc::UnboundedReceiver<RpcNotification>,
}

impl Notifications {
    /// The next notification; `None` once the client has stopped.
    pub async fn next(&mut self) -> Option<RpcNotification> {
        self.rx.recv().await
    }
}

impl Stream for Notifications {
    type Item = RpcNotification;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<RpcNotification>> {
        self.rx.poll_recv(cx)
    }
}
