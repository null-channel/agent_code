//! The rules the validator checks and the violations it reports.

use std::fmt;

/// One class of rule a driver's event sequence must hold to. Each maps to a
/// numbered guarantee in [`crate::driver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
    /// The first event is not `ready`, or `ready` came twice.
    ReadyFirst,
    /// `turn_started` without a pending `start_turn` call (checked only when
    /// calls are recorded).
    TurnNotRequested,
    /// `turn_started` while a turn runs.
    TurnOverlap,
    /// A turn id, item id or request id was used twice.
    DuplicateId,
    /// `turn_completed` with no running turn, or naming another turn.
    TurnMismatch,
    /// A turn ended (or the sequence ended) with items still in progress, or
    /// a turn started while items from outside a turn were still open.
    ItemNotCompleted,
    /// The sequence ended while a turn was running (no `fatal`).
    TurnNotCompleted,
    /// A delta, update or completion for an item that is not in progress,
    /// or a reference (`parent_id`, request `item_id`) to an unknown item.
    UnknownItem,
    /// `item_started` with a final status.
    ItemStatus,
    /// A delta on a channel that does not fit the item.
    DeltaChannel,
    /// An update that changes the item's kind or sets a final status.
    InvalidPatch,
    /// A `user_message` item from the driver.
    UserMessage,
    /// `request_withdrawn` (or a resolution) for a request that is not open.
    RequestLifecycle,
    /// An event after `fatal` or after `close` returned.
    AfterEnd,
    /// Usage that looks like increments or running session totals.
    UsageNotPerTurn,
    /// Usage carrying `duration_ms` or `changes`, which the server measures.
    UsageServerFields,
    /// Something the declared capabilities forbid.
    Capability,
    /// `turn_completed` whose `error` does not match its stop reason.
    StopReasonError,
    /// A `session_title` with an empty title, or a second one in a session.
    SessionTitle,
    /// An event type this version does not know.
    UnknownEvent,
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// One broken rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Index of the offending event in the session's sequence (0-based), or
    /// the sequence length for problems found at the end.
    pub index: usize,
    /// Which rule.
    pub rule: Rule,
    /// What happened.
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "event {}: {}: {}", self.index, self.rule, self.message)
    }
}
