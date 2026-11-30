//! Sync: `session/subscribe`, `session/unsubscribe`, `session/items` and
//! `session/item` (protocol.md section 8).
//!
//! Message size: the server never emits a message over
//! [`MAX_MESSAGE_BYTES`](crate::framing::MAX_MESSAGE_BYTES), or over the
//! client's `window.max_bytes` when smaller. To stay under it, it returns
//! fewer items (with `has_older: true`), leaves out image data in
//! `user_message` items (fetch the full item with `session/item`), or falls
//! back from a replay to a snapshot.
//!
//! Partial turns: a snapshot and a `session/items` page shrink at item
//! granularity, not only by whole turns, so the newest items are always
//! deliverable however large one turn is. The oldest turn included may
//! therefore be partial (only its most recent items). `has_older` is true
//! whenever older items or turns exist; the client pages further back with
//! `session/items` and `before_item` set to the oldest item id it holds.
//!
//! In-progress items: their current state comes from `in_flight` (in both
//! subscribe modes), never from replayed events. `item.updated` and
//! `item.delta` are ephemeral and are not replayed.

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
    /// (or `window.max_bytes`): it returns fewer items with
    /// `has_older: true` (the oldest turn included may then be partial),
    /// leaves out image data, or sends a snapshot instead of a replay that
    /// would be too large. The state of items still in progress comes from
    /// `in_flight`, never from replayed events. A client that meets a mode it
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
///
/// The replay holds only durable events, so it never contains `item.updated`
/// or `item.delta`: the state of items still in progress comes from
/// `in_flight` alone. When the replay would exceed the size limit, the server
/// sends a snapshot instead (whose oldest turn may be partial; see
/// `SessionSnapshot`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionReplay {
    /// The missing durable events, in `seq` order, starting at
    /// `after_seq + 1`. Empty when the client is up to date.
    pub events: Vec<Event>,
    /// Every item still in progress, with everything accumulated so far
    /// (including updates and delta text the client missed while away). Each
    /// replaces the client's copy of that item. Same meaning as in the
    /// snapshot. The only source of in-progress state in a replay.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub in_flight: Vec<Item>,
    /// The `seq` of the last durable event.
    pub last_seq: u64,
}

/// The `snapshot` form of the subscribe result. It replaces everything the
/// client held for the session; events that arrive after the response
/// (deltas included) apply on top of it. Items may have their image data
/// left out.
///
/// Also the fallback when a replay would be too large. To stay under the size
/// limit the server includes fewer items, newest first, so the oldest turn
/// included may be partial (only its most recent items); `has_older` is then
/// true and the client pages back with `session/items` and `before_item` set
/// to the oldest item id it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSnapshot {
    /// The session.
    pub session: Session,
    /// The most recent `window.turns` turns, oldest first (fewer when the
    /// size limit requires it). Rewound turns are included. The oldest may be
    /// partial: only its most recent items are in `items`.
    pub turns: Vec<Turn>,
    /// Items of those turns that are no longer in progress, in creation
    /// order: the newest ones, as many as fit.
    pub items: Vec<Item>,
    /// Requests of those turns plus every request still open, oldest first.
    pub requests: Vec<Request>,
    /// Every item still in progress, with everything accumulated so far.
    /// Not repeated in `items`. Later deltas and updates apply to these.
    pub in_flight: Vec<Item>,
    /// The `seq` of the last durable event the snapshot includes.
    pub last_seq: u64,
    /// True whenever older items or turns exist (including older items of a
    /// partial oldest turn); page them with `session/items` and
    /// `before_item` set to the oldest item id the client holds.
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

/// Params of `session/items`: page history older than a given turn or item.
///
/// Exactly one of `before_turn` and `before_item` must be set; neither or
/// both is `invalid_params`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionItemsParams {
    /// The session.
    pub session_id: SessionId,
    /// Return turns before this one. Absent when `before_item` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_turn: Option<TurnId>,
    /// Return items older than this one (usually the oldest item the client
    /// holds), with the turns they belong to, including the rest of this
    /// item's own turn. Absent when `before_turn` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_item: Option<ItemId>,
    /// Maximum turns to return. Absent for 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Result of `session/items`: the newest window of what is older than the
/// cursor. Like the snapshot, never larger than `MAX_MESSAGE_BYTES`: the
/// server returns fewer items (with `has_older`) or leaves out image data to
/// stay under it, so the oldest turn included may be partial (only its most
/// recent items). At least the newest older item is always delivered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionItemsResult {
    /// The turns the returned items belong to, oldest first, at most
    /// `limit`. With `before_item`, the first is (or ends with) that item's
    /// own turn when it has older items. Rewound turns are included.
    pub turns: Vec<Turn>,
    /// The returned items, in creation order: the newest items older than
    /// the cursor, as many as fit.
    pub items: Vec<Item>,
    /// Every request of those turns, oldest first.
    pub requests: Vec<Request>,
    /// True whenever older items or turns exist; page on with `before_item`
    /// set to the oldest item id the client now holds.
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
