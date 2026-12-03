//! Messages from client handles to the connection task.

use ac_protocol::SessionId;
use ac_protocol::jsonrpc::RpcNotification;
use ac_protocol::sync::SubscribeWindow;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::error::CallError;
use crate::queue::QueueTx;
use crate::subscription::{ServerFeedUpdate, SessionUpdate};

/// A reply channel for a call.
pub(crate) type CallReply = oneshot::Sender<Result<Value, CallError>>;
/// A reply channel for a subscription.
pub(crate) type SubscribeReply = oneshot::Sender<Result<(), CallError>>;

/// What a handle asks the connection task to do.
pub(crate) enum Command {
    /// Send a request (now, or once connected) and answer `reply`.
    Call {
        id: i64,
        method: String,
        params: Option<Value>,
        reply: CallReply,
    },
    /// Forget a call: its caller timed out or went away.
    Cancel { id: i64 },
    /// Subscribe to a session and keep the subscription across reconnects.
    SubscribeSession {
        session_id: SessionId,
        after_seq: Option<u64>,
        window: Option<SubscribeWindow>,
        token: u64,
        tx: QueueTx<SessionUpdate>,
        reply: SubscribeReply,
    },
    /// Resubscribe a session without a cursor, for a snapshot: its
    /// consumer could not apply what it was sent.
    Resync { session_id: SessionId, token: u64 },
    /// Drop a session subscription.
    UnsubscribeSession { session_id: SessionId, token: u64 },
    /// Join the server feed.
    SubscribeServer {
        token: u64,
        tx: QueueTx<ServerFeedUpdate>,
        reply: SubscribeReply,
    },
    /// Leave the server feed.
    UnsubscribeServer { token: u64 },
    /// Receive every notification as it arrives.
    Notifications { tx: QueueTx<RpcNotification> },
    /// Stop: fail outstanding calls and close the connection.
    Close,
}
