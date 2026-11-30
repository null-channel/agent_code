//! The [`Driver`] and [`DriverSession`] traits (agents.md section 2).
//!
//! A [`Driver`] knows how to run one kind of agent harness. The server holds
//! one instance per driver kind (see [`crate::DriverRegistry`]) and calls
//! [`Driver::open`] once per session. The returned [`DriverSession`] is owned
//! by that session's actor task. Everything the session does flows back as
//! [`DriverEvent`]s on the channel the server passes to `open`.
//!
//! This page is the contract between the server and every driver. The rules
//! below are what [`crate::conformance`] checks.
//!
//! # `open` and `ready`
//!
//! - `open` returns once the session accepts calls. Before it returns `Ok`,
//!   the driver has sent exactly one [`DriverEvent::Ready`] on the channel,
//!   and it is the first event of the session. Nothing is sent before it.
//! - The value returned by `open` is the session. Its
//!   [`DriverSession::capabilities`] at that moment are the session's opening
//!   capabilities. The `ready` event carries the configuration in effect and
//!   the resume token (absent when the driver cannot resume); its
//!   `capabilities` member is absent or equal to the opening capabilities.
//!   An adapter for a protocol whose open result and ready notification
//!   arrive separately (the stdio driver protocol) sends `ready` built from
//!   the open result when the driver has not sent one by then.
//! - On error `open` sends no events at all, and has started nothing that
//!   outlives the call.
//! - Resuming (`OpenParams::resume` set) needs the `resume` capability, or a
//!   token this driver issued from [`DriverSession::fork`]. A resumed session
//!   does not replay history: the server already has it.
//!
//! # Ordering guarantees a driver gives
//!
//! For one session, in channel order:
//!
//! 1. `ready` first, exactly once.
//! 2. `turn_started` only in answer to [`DriverSession::start_turn`], and
//!    sent before `start_turn` returns `Ok`. If `start_turn` fails no turn
//!    started. At most one turn runs at a time; turn ids are unique within
//!    the session.
//! 3. Every `turn_started` is followed by exactly one `turn_completed` with
//!    the same `turn_id`, unless `fatal` comes first.
//! 4. `item_started` comes before any `item_delta`, `item_updated` or
//!    `item_completed` for that id. An `item_completed` for an id never
//!    started is allowed and means the item started and finished at once.
//!    Item ids are unique within the session: an id is started at most once
//!    and completed at most once. A `parent_id` names an item already seen.
//! 5. Deltas and updates are only for items in progress (started and not
//!    completed). A delta's channel fits the item: `text` for
//!    `agent_message` and `reasoning`, `output` for a `tool_call` that has a
//!    `terminal` block. An update's body has the item's kind, and its status
//!    is not final: a final status arrives only with `item_completed`.
//! 6. Every item started during a turn is completed (with any final status)
//!    before that turn's `turn_completed`. An item started while no turn runs
//!    is completed before the next `turn_started`.
//! 7. Request ids are unique within the session. `request_withdrawn` names a
//!    request that is open: opened, not yet resolved and not yet withdrawn.
//!    On interrupt the driver withdraws the requests it stops waiting on. A
//!    request still open when its turn completes is expired by the server.
//! 8. `usage` and `turn_completed.usage` are per-turn figures: within a turn
//!    each `usage` is the running total for that turn so far, never an
//!    increment and never a session total. Drivers leave out `duration_ms`
//!    and `changes`.
//! 9. No `user_message` items, ever.
//! 10. Nothing a capability forbids: no `question` request without
//!     `questions`, no `reasoning` items with `reasoning: none`, no `plan`
//!     items without `plan`, no `subagent` tool calls without `subagents`, no
//!     `rate_limit` without `rate_limits`, no usage figures beyond the
//!     declared `usage` and `cost` detail.
//! 11. After `fatal`, nothing more for this session. After `close` returns,
//!     nothing more either.
//!
//! # What the server guarantees a driver
//!
//! - Calls on one session never overlap: every method takes `&mut self` and
//!   the actor awaits each call before making the next.
//! - The server drains the event channel independently of its calls, so a
//!   driver may send events (and await a full channel) from inside a method.
//! - It never calls `start_turn` while a turn is running, that is between a
//!   successful `start_turn` and the matching `turn_completed`. It never
//!   calls `steer` without a running turn, and calls `fork` and `rewind` only
//!   while no turn runs. A driver that is called out of order anyway answers
//!   [`DriverError::InvalidState`].
//! - It calls an optional method only when the matching capability is
//!   declared, and sends `image` blocks only with `images`. A driver that is
//!   called anyway answers [`DriverError::Unsupported`] naming the
//!   capability.
//! - `interrupt` may arrive at any time, including when the turn has just
//!   ended; with no turn running it is a no-op returning `Ok`.
//! - `resolve_request` names a request the server saw open. It may race with
//!   the driver withdrawing it or the turn ending; the driver then answers
//!   [`DriverError::NotFound`] and the server marks the request expired.
//! - After `fatal` the server calls nothing but `close` (or drops the
//!   session).
//!
//! # Methods return promptly
//!
//! A method does what it names and returns; it never waits for a turn to
//! finish. `start_turn` returns once the turn has started (after
//! `turn_started` was sent); the turn's work goes on in the background and
//! ends with `turn_completed`. `interrupt` returns once the harness has been
//! told to stop; `turn_completed` (normally with stop reason `interrupted`,
//! or whatever ended the turn first) follows, possibly before `interrupt`
//! returns. `set_config` returns once the change is accepted, saying in its
//! [`ConfigEffect`] when it applies.
//!
//! # Cancellation and shutdown
//!
//! - Method futures are not cancel-safe. If the server drops one before it
//!   completes (a timeout), it treats the session as broken and closes or
//!   drops it; it never makes further calls on it.
//! - `close` ends the session cleanly: a running turn is ended as
//!   `interrupt` would (open items completed or cancelled, open requests
//!   withdrawn, `turn_completed` sent), the harness is stopped, and once
//!   `close` returns no more events are sent. After `fatal`, `close` returns
//!   promptly. `close` is idempotent in effect: closing a dead session is
//!   `Ok`.
//! - Dropping a session without `close` (server shutdown, a dropped future)
//!   must not leak: the driver stops the harness and its child processes
//!   (for example with `kill_on_drop`) and sends nothing further.
//! - If the receiving end of the event channel is dropped, the driver treats
//!   the session as abandoned: it stops work and the harness.
//! - A harness that dies or stops responding ends the session with one
//!   `fatal` event (no `turn_completed` for a running turn). Later calls
//!   return [`DriverError::Crashed`].
//!
//! # Config changes
//!
//! `set_config` does not echo a `config_changed` event for the key it set.
//! The driver sends `config_changed` only for changes the harness made by
//! itself, or when the change altered something else too (another value, or
//! the capabilities, for example effort choices that depend on the model).
//! A key the driver does not offer is [`DriverError::Unsupported`] with
//! capability `config`; a permission mode it does not enforce natively is
//! `Unsupported` with capability `permission_mode`; a value of the wrong type
//! or outside the allowed choices is [`DriverError::InvalidParams`].

use std::sync::Arc;

use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverEvent, DriverProbeParams, OpenParams, ProbeReport,
    Resolution, ResumeToken,
};
use ac_protocol::model::{Capabilities, ConfigEffect, ConfigValue, ContentBlock};
use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::host::DriverHost;

/// The sending half of a session's event channel. The server creates the
/// channel (bounded) and keeps the receiver.
pub type EventSender = mpsc::Sender<DriverEvent>;

/// Code that knows how to run one kind of agent harness.
///
/// One instance serves every session of its kind; it is shared behind an
/// `Arc` and called from many tasks.
#[async_trait]
pub trait Driver: Send + Sync {
    /// Static facts about the driver: its kind (the `driver = "..."` value
    /// in config), display name and version. Cheap and constant.
    fn descriptor(&self) -> DriverDescriptor;

    /// Finds out whether the agent's harness is installed, its version,
    /// whether it is signed in, and which models and options it offers.
    ///
    /// Never fails: problems are reported in the [`ProbeReport`] (for
    /// example `installed: false` with a `message` saying how to install).
    /// Starts no session and leaves nothing running.
    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport;

    /// Opens a new session, or resumes one when `params.resume` is set.
    ///
    /// `host` offers the server's services for this session, scoped to its
    /// workspace. `events` is the session's event channel; the driver keeps
    /// it for the life of the session. See the module documentation for what
    /// is sent before this returns.
    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError>;
}

/// One open session with an agent harness, owned by the server's session
/// actor. See the module documentation for the rules every method follows.
#[async_trait]
pub trait DriverSession: Send {
    /// The session's capabilities as last announced: the opening ones, or
    /// the latest a `ready` or `config_changed` event carried.
    fn capabilities(&self) -> Capabilities;

    /// Starts a turn with the user's input, exactly as the client sent it.
    ///
    /// The driver lowers `file`, `selection` and `diagnostics` blocks for its
    /// harness (see [`crate::lower`]) and emits no `user_message` item.
    /// Returns once `turn_started` has been sent. Errors:
    /// [`DriverError::InvalidState`] while a turn runs or after `fatal`
    /// ([`DriverError::Crashed`] is also fine there),
    /// [`DriverError::Unsupported`] (`images`) for an image without the
    /// `images` capability.
    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError>;

    /// Asks the running turn to stop. With no turn running, a no-op that
    /// returns `Ok`. The turn ends with `turn_completed`; open requests are
    /// withdrawn and open items completed or cancelled first.
    async fn interrupt(&mut self) -> Result<(), DriverError>;

    /// Answers an open request by its driver-local id. An unknown
    /// resolution type is treated as `declined`. Errors:
    /// [`DriverError::NotFound`] when the request is not open (unknown,
    /// already resolved, withdrawn, or its turn ended);
    /// [`DriverError::InvalidParams`] when the resolution does not fit the
    /// request (for example an option id it does not offer).
    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError>;

    /// Sets one configuration value (`model`, `effort`, `permission_mode` or
    /// a driver-defined key from `capabilities.config`). Returns once the
    /// change is accepted, saying when it takes effect. See "Config changes"
    /// in the module documentation for errors and events.
    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError>;

    /// Closes the session: ends a running turn as `interrupt` would, stops
    /// the harness, and sends nothing after returning. Closing a session
    /// that already sent `fatal` returns `Ok` promptly.
    async fn close(self: Box<Self>) -> Result<(), DriverError>;

    /// Adds input to the running turn. Needs the `steer` capability; the
    /// default returns `Unsupported` naming `steer`. Errors with
    /// [`DriverError::InvalidState`] when no turn runs.
    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        let _ = input;
        Err(unsupported("steer"))
    }

    /// Forks the session: the fork holds turn `at` and everything before it
    /// (the latest turn that has not been rewound when `at` is `None`).
    /// Returns a token that opens the fork with [`Driver::open`]; this
    /// session is unchanged. Needs the `fork` capability; the default
    /// returns `Unsupported` naming `fork`. Errors:
    /// [`DriverError::NotFound`] for an unknown turn,
    /// [`DriverError::InvalidState`] for a rewound turn.
    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        let _ = at;
        Err(unsupported("fork"))
    }

    /// Rewinds the conversation to before turn `to`: that turn and every
    /// later one are removed (and their file changes too, for
    /// `conversation_and_files`). Needs `rewind` other than `none`; the
    /// default returns `Unsupported` naming `rewind`. Errors:
    /// [`DriverError::NotFound`] for an unknown or already rewound turn.
    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        let _ = to;
        Err(unsupported("rewind"))
    }
}

/// The typed "unsupported" error naming a capability (a field name of
/// [`Capabilities`], or `permission_mode` / `config`).
pub fn unsupported(capability: &str) -> DriverError {
    DriverError::Unsupported {
        capability: capability.to_owned(),
    }
}
