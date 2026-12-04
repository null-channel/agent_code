//! Driver events (agents.md section 3).
//!
//! A driver emits [`DriverEvent`]s; the session actor assigns server ids and
//! sequence numbers, stores what is durable and publishes client events.
//! Ids inside driver events are driver-local strings.
//!
//! Rules for drivers:
//!
//! - A turn starts only when the host calls `turn/start`; a driver never
//!   starts one by itself, and emits `turn_started` only in answer to it.
//! - Drivers never emit `user_message` items; the server records them.
//! - An item emitted while no turn is running is attached by the server to
//!   the most recent turn that has not been rewound; if there is none, the
//!   server holds it until the next turn starts.
//! - `item_updated` patches may leave delta-fed fields empty to keep what
//!   has accumulated (see [`ItemPatch`]).
//! - `item_completed` is final regardless: an item whose status is not a
//!   known final status (`in_progress`, absent or unknown) is treated as
//!   `completed` ([`DriverItem::normalize_completed`]).
//! - `usage` and `turn_completed` carry per-turn figures, never running
//!   session totals.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::driver::error::DriverError;
use crate::driver::types::{DriverItem, DriverRequest, RateLimitInfo, ResumeToken};
use crate::model::{Capabilities, DeltaChannel, ItemPatch, SessionConfig, StopReason, Usage};
use crate::open_union;

open_union! {
    /// One event from a driver session, tagged by `type`.
    #[tag = "type"]
    pub enum DriverEvent {
        /// The session is open.
        Ready = "ready" (ReadyEvent),
        /// A turn started.
        TurnStarted = "turn_started" (TurnStartedEvent),
        /// An item started.
        ItemStarted = "item_started" (ItemStartedEvent),
        /// Streaming text or command output for an item in progress.
        ItemDelta = "item_delta" (ItemDeltaEvent),
        /// An item in progress changed, for example a tool call gained a
        /// title or a plan entry changed status.
        ItemUpdated = "item_updated" (ItemUpdatedEvent),
        /// An item reached a final status, with its final content.
        ItemCompleted = "item_completed" (ItemCompletedEvent),
        /// A permission or question request opened.
        RequestOpened = "request_opened" (RequestOpenedEvent),
        /// The agent stopped waiting on a request, for example after an
        /// interrupt. The server marks it `expired`.
        RequestWithdrawn = "request_withdrawn" (RequestWithdrawnEvent),
        /// Running usage totals for the current turn.
        Usage = "usage" (UsageEvent),
        /// Rate-limit state. Needs the `rate_limits` capability.
        RateLimit = "rate_limit" (RateLimitEvent),
        /// The harness changed model or mode by itself, or the options it
        /// offers changed.
        ConfigChanged = "config_changed" (ConfigChangedEvent),
        /// The agent named the session. At most once, during the first turn
        /// of a new session; never for a resumed one, and never when the
        /// session was opened with a title (`OpenParams.title`).
        SessionTitle = "session_title" (SessionTitleEvent),
        /// The turn ended.
        TurnCompleted = "turn_completed" (TurnCompletedEvent),
        /// The driver session died or cannot continue. No further events
        /// follow for this session.
        Fatal = "fatal" (FatalEvent),
    }
}

/// Data of `ready`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReadyEvent {
    /// Reopens this session later. Absent when the driver cannot resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_token: Option<ResumeToken>,
    /// The configuration in effect.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: SessionConfig,
    /// The session's capabilities when they differ from what `session/open`
    /// returned (for example after the harness reported its own). Absent
    /// when unchanged.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub capabilities: Option<Capabilities>,
}

/// Data of `turn_started`. Emitted only in answer to the host's `turn/start`:
/// drivers never start turns by themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartedEvent {
    /// Driver-local turn id, used in `turn_completed`, `session/fork` and
    /// `session/rewind`.
    pub turn_id: String,
}

/// Data of `item_started`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemStartedEvent {
    /// The item, in the current turn (or, when none is running, attached by
    /// the server to the most recent turn that has not been rewound, or held
    /// until the next turn when there is none). Never a `user_message`.
    pub item: DriverItem,
}

/// Data of `item_delta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemDeltaEvent {
    /// Driver-local item id.
    pub item_id: String,
    /// Which field to append to.
    pub channel: DeltaChannel,
    /// The text to append.
    pub text: String,
}

/// Data of `item_updated`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemUpdatedEvent {
    /// Driver-local item id.
    pub item_id: String,
    /// The fields that changed. In a present `body`, an empty `text` (agent
    /// message, reasoning) or an empty terminal `output` means "keep what has
    /// accumulated from deltas"; terminal blocks are matched in order. Leave
    /// those fields empty unless you mean to replace them. The server merges
    /// with `Item::merge_driver_patch`.
    #[serde(deserialize_with = "crate::util::object")]
    pub patch: ItemPatch,
}

/// Data of `item_completed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemCompletedEvent {
    /// The full, final item, delta-fed text included. Final regardless: a
    /// status that is not `completed`, `failed` or `cancelled` (including an
    /// unknown one) is read as `completed`
    /// ([`DriverItem::normalize_completed`]).
    pub item: DriverItem,
}

/// Data of `request_opened`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RequestOpenedEvent {
    /// The request.
    pub request: DriverRequest,
}

/// Data of `request_withdrawn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RequestWithdrawnEvent {
    /// Driver-local request id.
    pub request_id: String,
}

/// Data of `usage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageEvent {
    /// Totals for the current turn so far: per-turn figures, not increments
    /// and not running session totals (a driver whose harness reports only
    /// session totals subtracts). The driver leaves out `duration_ms` and
    /// `changes`; the server measures those.
    #[serde(deserialize_with = "crate::util::object")]
    pub usage: Usage,
}

/// Data of `rate_limit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RateLimitEvent {
    /// The state.
    pub info: RateLimitInfo,
}

/// Data of `config_changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigChangedEvent {
    /// The configuration now in effect, complete.
    #[serde(deserialize_with = "crate::util::object")]
    pub config: SessionConfig,
    /// The session's capabilities, complete, when they changed with the
    /// configuration: for harnesses whose options change during a session
    /// (for example effort choices that depend on the model). Absent when
    /// unchanged. The server publishes them in `session.updated`.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub capabilities: Option<Capabilities>,
}

/// Data of `session_title`: the agent's name for the session.
///
/// A driver sends it at most once per session, during the session's first
/// turn (it may arrive after that turn's `turn_completed`, when the title is
/// made alongside the turn). It never sends one for a resumed session, nor
/// when the session was opened with `OpenParams.title`. The server uses the
/// title when the session has none or only the provisional one it took from
/// the first prompt, after tidying it (one line, no surrounding quotes, no
/// final full stop, at most 80 characters); a title a person set is never
/// replaced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionTitleEvent {
    /// The title. Must not be empty.
    pub title: String,
    /// What making the title cost, when the driver made a model call of its
    /// own for it (for example a separate request to a small model). The
    /// server records it as a usage row with purpose `title`, whether or not
    /// it uses the title. Absent when the title cost nothing extra (the
    /// harness made it anyway, or it came with the turn's own usage).
    ///
    /// The model that made the title, when it is not the session's, is
    /// named in a single `models` entry (with the same tokens), whatever
    /// the session's `usage` capability: the server records and prices the
    /// row under that model. Without one the row goes under the session's
    /// model.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub usage: Option<Usage>,
}

/// Data of `turn_completed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnCompletedEvent {
    /// Driver-local turn id from `turn_started`.
    pub turn_id: String,
    /// Why the agent stopped.
    pub stop_reason: StopReason,
    /// Final usage for the turn: per-turn figures, not session totals.
    /// Absent when the driver reports none.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub usage: Option<Usage>,
    /// What went wrong, when `stop_reason` is `error`. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Data of `fatal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FatalEvent {
    /// What went wrong.
    pub error: DriverError,
}
