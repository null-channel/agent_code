//! Sync: `session/subscribe`, `session/unsubscribe`, `session/items` and
//! `session/item` (protocol.md section 8).
//!
//! Message size: the server never emits a message over
//! [`MAX_MESSAGE_BYTES`](crate::framing::MAX_MESSAGE_BYTES), or over the
//! client's `window.max_bytes` when smaller. To stay under it, it returns
//! fewer turns (with `has_older: true`), leaves out image data in
//! `user_message` items (fetch the full item with `session/item`), or falls
//! back from a replay to a snapshot.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::events::Event;
use crate::ids::{ItemId, SessionId, TurnId};
use crate::model::{Item, Request, Session, Turn};
use crate::open_union;

/// Params of `session/subscribe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSubscribeParams {
    /// The session.
    pub session_id: SessionId,
    /// The last `seq` the client has applied. When it is inside the retained
    /// event log the server replays what is missing; otherwise (including
    /// when it is greater than the server's `last_seq`, for example after the
    /// server's data was reset) it sends a snapshot. Absent for a snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_seq: Option<u64>,
    /// How much a snapshot includes. Absent for the defaults.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub window: Option<SubscribeWindow>,
}

/// How much a snapshot includes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubscribeWindow {
    /// The number of most recent turns. Absent for 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<u32>,
    /// The largest response, in bytes, the client wants, for clients with a
    /// smaller limit than `MAX_MESSAGE_BYTES`. The server returns fewer turns
    /// or leaves out image data to stay under it. Absent for
    /// `MAX_MESSAGE_BYTES`; larger values are capped at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
}

open_union! {
    /// Result of `session/subscribe`, tagged by `mode`. Live events with
    /// `seq > last_seq` follow the response, and every event that arrives
    /// after the response (deltas included) applies on top of it.
    ///
    /// The server never makes this response larger than `MAX_MESSAGE_BYTES`
    /// (or `window.max_bytes`): it returns fewer turns with
    /// `has_older: true`, leaves out image data, or sends a snapshot instead
    /// of a replay that would be too large. A client that meets a mode it
    /// does not know subscribes again without `after_seq`.
    #[tag = "mode"]
    pub enum SessionSubscribeResult {
        /// The durable events the client missed.
        Replay = "replay" (SessionReplay),
        /// The current state. (Boxed: it is much larger than a replay.)
        Snapshot = "snapshot" (Box<SessionSnapshot>),
    }
}

impl SessionSubscribeResult {
    /// The `seq` live events continue after. `None` for a mode this version
    /// does not know.
    pub fn last_seq(&self) -> Option<u64> {
        match self {
            Self::Replay(r) => Some(r.last_seq),
            Self::Snapshot(s) => Some(s.last_seq),
            Self::Unknown(u) => u.fields.get("last_seq").and_then(serde_json::Value::as_u64),
        }
    }
}

/// The `replay` form of the subscribe result.
///
/// Apply `events` in order, then replace the client's copy of each item in
/// `in_flight`; deltas and other events that arrive after the response apply
/// on top. Items in replayed events may have their image data left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionReplay {
    /// The missing durable events, in `seq` order, starting at
    /// `after_seq + 1`. Empty when the client is up to date.
    pub events: Vec<Event>,
    /// Every item still in progress, with everything accumulated so far
    /// (including delta text the client may have missed while away). Each
    /// replaces the client's copy of that item. Same meaning as in the
    /// snapshot.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub in_flight: Vec<Item>,
    /// The `seq` of the last durable event.
    pub last_seq: u64,
}

/// The `snapshot` form of the subscribe result. It replaces everything the
/// client held for the session; events that arrive after the response
/// (deltas included) apply on top of it. Items may have their image data
/// left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSnapshot {
    /// The session.
    pub session: Session,
    /// The most recent `window.turns` turns, oldest first (fewer when the
    /// size limit requires it). Rewound turns are included.
    pub turns: Vec<Turn>,
    /// Items of those turns that are no longer in progress, in creation
    /// order.
    pub items: Vec<Item>,
    /// Requests of those turns plus every request still open, oldest first.
    pub requests: Vec<Request>,
    /// Every item still in progress, with everything accumulated so far.
    /// Not repeated in `items`. Later deltas apply to these.
    pub in_flight: Vec<Item>,
    /// The `seq` of the last durable event the snapshot includes.
    pub last_seq: u64,
    /// True when older turns exist; page them with `session/items`.
    pub has_older: bool,
}

/// Params of `session/unsubscribe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionUnsubscribeParams {
    /// The session.
    pub session_id: SessionId,
}

/// Result of `session/unsubscribe`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionUnsubscribeResult {}

/// Params of `session/items`: page turns older than a given one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionItemsParams {
    /// The session.
    pub session_id: SessionId,
    /// Return turns before this one (usually the oldest turn the client
    /// has).
    pub before_turn: TurnId,
    /// Maximum turns to return. Absent for 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Result of `session/items`. Like the snapshot, never larger than
/// `MAX_MESSAGE_BYTES`: the server returns fewer turns (with `has_older`)
/// or leaves out image data to stay under it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionItemsResult {
    /// Up to `limit` turns immediately before `before_turn`, oldest first.
    /// Rewound turns are included.
    pub turns: Vec<Turn>,
    /// Every item of those turns, in creation order.
    pub items: Vec<Item>,
    /// Every request of those turns, oldest first.
    pub requests: Vec<Request>,
    /// True when still older turns exist.
    pub has_older: bool,
}

/// Params of `session/item`: one item in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionItemParams {
    /// The session.
    pub session_id: SessionId,
    /// The item.
    pub item_id: ItemId,
}

/// Result of `session/item`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionItemResult {
    /// The item in full: image data is never left out here. (Content the
    /// server truncated when storing it, marked `truncated`, stays
    /// truncated.)
    pub item: Item,
}
