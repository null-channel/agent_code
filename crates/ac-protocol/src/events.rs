//! Events: the `event` notification (protocol.md section 7).
//!
//! Every event is one [`Event`]: an envelope (`scope`, `session_id`, `seq`,
//! `ts`) plus a payload tagged by `type` with its content in `data`. The
//! envelope parses even for an event type this version does not know, so a
//! client can still advance its cursor.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{ItemId, SessionId, TurnId};
use crate::model::{
    AgentInfo, CheckpointPosition, DeltaChannel, Item, ItemPatch, Machine, Project, Request,
    SessionPatch, SessionSummary, Turn, Usage,
};
use crate::timestamp::Timestamp;
use crate::{driver::RateLimitInfo, open_enum, open_union};

/// The notification method that carries every event.
pub const EVENT_METHOD: &str = "event";

/// Params of the `event` notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    /// Which feed the event belongs to.
    pub scope: EventScope,
    /// The session, for `session` scope events. Absent for `server` scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// For durable events: the session's sequence number, increasing by one
    /// per durable event with no gaps. Absent for ephemeral events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// When the server emitted it.
    pub ts: Timestamp,
    /// The type and its data.
    #[serde(flatten)]
    pub payload: EventPayload,
}

open_enum! {
    /// Which feed an event belongs to.
    pub enum EventScope {
        /// One session's feed, after `session/subscribe`.
        Session = "session",
        /// The server-wide feed, after `server/subscribe`.
        Server = "server",
    }
}

/// Whether an event is stored and sequenced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Durability {
    /// Stored, carries `seq`, replayed on resubscribe.
    Durable,
    /// Not stored, no `seq`; lost if the client is not connected.
    Ephemeral,
}

/// One row of the event table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EventInfo {
    /// The `type` value.
    pub name: &'static str,
    /// The feed it belongs to.
    pub scope: &'static str,
    /// Whether it is durable.
    pub durability: Durability,
    /// The data type name (also its JSON Schema definition name).
    pub data: &'static str,
}

macro_rules! events {
    ($(
        $(#[doc = $doc:literal])*
        $variant:ident = $name:literal as $konst:ident, $scope:literal, $dur:ident, $data:ident;
    )+) => {
        open_union! {
            /// The type of an event and its data.
            #[tag = "type", content = "data"]
            pub enum EventPayload {
                $( $(#[doc = $doc])* $variant = $name ($data), )+
            }
        }

        /// Event type name constants.
        pub mod names {
            $(
                #[doc = concat!("`", $name, "`")]
                pub const $konst: &str = $name;
            )+
        }

        /// The event table, in protocol.md order.
        pub const EVENTS: &[EventInfo] = &[
            $( EventInfo {
                name: $name,
                scope: $scope,
                durability: Durability::$dur,
                data: stringify!($data),
            }, )+
        ];

        impl EventPayload {
            /// The table row for this payload's type. `None` for an unknown
            /// type.
            pub fn info(&self) -> Option<&'static EventInfo> {
                event_info(self.tag())
            }

            /// Whether this payload is durable. `None` for an unknown type.
            pub fn durability(&self) -> Option<Durability> {
                self.info().map(|i| i.durability)
            }
        }

        pub(crate) fn register_event_schemas(g: &mut schemars::SchemaGenerator) {
            $( g.subschema_for::<$data>(); )+
        }
    };
}

/// Looks up an event type.
pub fn event_info(name: &str) -> Option<&'static EventInfo> {
    EVENTS.iter().find(|e| e.name == name)
}

events! {
    /// Session fields changed.
    SessionUpdated = "session.updated" as SESSION_UPDATED, "session", Durable, SessionPatch;
    /// A turn started.
    TurnStarted = "turn.started" as TURN_STARTED, "session", Durable, TurnStartedData;
    /// A turn ended, with final usage and checkpoint.
    TurnCompleted = "turn.completed" as TURN_COMPLETED, "session", Durable, TurnCompletedData;
    /// A revert removed turns from the agent's conversation. The turns are
    /// kept; clients set their `rewound_at`.
    TurnsRewound = "turns.rewound" as TURNS_REWOUND, "session", Durable, TurnsRewoundData;
    /// An item started.
    ItemStarted = "item.started" as ITEM_STARTED, "session", Durable, ItemStartedData;
    /// Streaming text or output for an item in progress.
    ItemDelta = "item.delta" as ITEM_DELTA, "session", Ephemeral, ItemDeltaData;
    /// Fields of an item in progress changed. Ephemeral: not stored and not
    /// replayed; a client that missed it gets the item's current state from
    /// `in_flight` or from `item.completed`.
    ItemUpdated = "item.updated" as ITEM_UPDATED, "session", Ephemeral, ItemUpdatedData;
    /// An item reached a final status.
    ItemCompleted = "item.completed" as ITEM_COMPLETED, "session", Durable, ItemCompletedData;
    /// A request opened.
    RequestOpened = "request.opened" as REQUEST_OPENED, "session", Durable, RequestOpenedData;
    /// A request was resolved or expired.
    RequestResolved = "request.resolved" as REQUEST_RESOLVED, "session", Durable, RequestResolvedData;
    /// Live usage for the running turn.
    UsageUpdated = "usage.updated" as USAGE_UPDATED, "session", Ephemeral, UsageUpdatedData;
    /// Live rate-limit state. Needs the `rate_limits` capability.
    RateLimitUpdated = "rate_limit.updated" as RATE_LIMIT_UPDATED, "session", Ephemeral, RateLimitUpdatedData;
    /// A checkpoint was taken.
    CheckpointCreated = "checkpoint.created" as CHECKPOINT_CREATED, "session", Durable, CheckpointCreatedData;
    /// The session's work was pushed to its project's remote, or a push
    /// was tried and failed.
    WorkspacePushed = "workspace.pushed" as WORKSPACE_PUSHED, "session", Durable, WorkspacePushedData;
    /// The client fell behind and must resubscribe with its last `seq`.
    SyncLost = "sync.lost" as SYNC_LOST, "session", Ephemeral, SyncLostData;
    /// A session was created.
    SessionCreated = "session.created" as SESSION_CREATED, "server", Ephemeral, SessionCreatedData;
    /// A session's summary fields changed.
    SessionChanged = "session.changed" as SESSION_CHANGED, "server", Ephemeral, SessionChangedData;
    /// A session was deleted.
    SessionDeleted = "session.deleted" as SESSION_DELETED, "server", Ephemeral, SessionDeletedData;
    /// An agent's availability or probe result changed.
    AgentChanged = "agent.changed" as AGENT_CHANGED, "server", Ephemeral, AgentChangedData;
    /// A project was added, changed or removed.
    ProjectChanged = "project.changed" as PROJECT_CHANGED, "server", Ephemeral, ProjectChangedData;
    /// A relayed machine was added or removed, or its status changed.
    MachineChanged = "machine.changed" as MACHINE_CHANGED, "server", Ephemeral, MachineChangedData;
}

/// Data of `turn.started`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartedData {
    /// The new turn, `running`.
    pub turn: Turn,
}

/// Data of `turn.completed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnCompletedData {
    /// The finished turn with `stop_reason`, final usage and checkpoint.
    pub turn: Turn,
}

/// Data of `turns.rewound`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnsRewoundData {
    /// The turns removed from the agent's conversation, oldest first. They
    /// stay in history and in usage.
    pub turn_ids: Vec<TurnId>,
    /// When it happened; the value of each turn's `rewound_at`.
    pub rewound_at: Timestamp,
}

/// Data of `item.started`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemStartedData {
    /// The new item, usually `in_progress`. Its turn may already have
    /// completed (an item the driver emitted between turns is attached to the
    /// most recent turn that has not been rewound).
    pub item: Item,
}

/// Data of `item.delta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemDeltaData {
    /// The item in progress.
    pub item_id: ItemId,
    /// Which field to append to.
    pub channel: DeltaChannel,
    /// The text to append.
    pub text: String,
}

/// Data of `item.updated`. The event is ephemeral (no `seq`, not stored):
/// replays never contain it, and the state of an item in progress after a
/// (re)subscribe comes from `in_flight`. Storing the full accumulated body on
/// every update would add nothing to a replay and grow the log quadratically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemUpdatedData {
    /// The item in progress.
    pub item_id: ItemId,
    /// The fields that changed. A present `body` is always the complete
    /// current body, including text accumulated from deltas: the client
    /// replaces the item's body with it and changes nothing else.
    #[serde(deserialize_with = "crate::util::object")]
    pub patch: ItemPatch,
}

/// Data of `item.completed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemCompletedData {
    /// The full, final item. Replaces whatever the client accumulated. Image
    /// data may be left out (see `ImageBlock`).
    pub item: Item,
}

/// Data of `request.opened`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RequestOpenedData {
    /// The new request, `open`.
    pub request: Request,
}

/// Data of `request.resolved`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RequestResolvedData {
    /// The request, now `resolved` or `expired`.
    pub request: Request,
}

/// Data of `usage.updated`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageUpdatedData {
    /// The running turn.
    pub turn_id: TurnId,
    /// Its usage so far.
    #[serde(deserialize_with = "crate::util::object")]
    pub usage: Usage,
}

/// Data of `rate_limit.updated`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RateLimitUpdatedData {
    /// The agent's rate-limit state. Clients store it as the session's
    /// `rate_limit`.
    pub info: RateLimitInfo,
}

/// Data of `checkpoint.created`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckpointCreatedData {
    /// The turn.
    pub turn_id: TurnId,
    /// Before or after it.
    pub position: CheckpointPosition,
    /// The checkpoint id, as in `Turn.checkpoint`.
    pub checkpoint: String,
}

/// Data of `sync.lost`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SyncLostData {
    /// Why, for logs. Absent when unspecified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Data of `session.created`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionCreatedData {
    /// The new session.
    pub session: SessionSummary,
}

/// Data of `session.changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionChangedData {
    /// The session with its new summary fields.
    pub session: SessionSummary,
}

/// Data of `session.deleted`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionDeletedData {
    /// The session as it was before deletion.
    pub session: SessionSummary,
}

/// Data of `agent.changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentChangedData {
    /// The agent as `agent/list` would now return it.
    pub agent: AgentInfo,
}

/// Data of `project.changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectChangedData {
    /// The project.
    pub project: Project,
    /// True when it was removed.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub removed: bool,
    /// Why it changed. Absent from older servers; treat an unknown value
    /// as an ordinary change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ProjectChangeReason>,
}

/// Data of `machine.changed`. When a machine connects, stops being
/// connected or is removed, the projects and sessions this server lists
/// change with it and no event is sent for each: a client lists projects
/// and sessions again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineChangedData {
    /// The machine as `machine/list` would now return it; as it was, when
    /// it was removed.
    pub machine: Machine,
    /// True when it was removed.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub removed: bool,
}

/// Data of `workspace.pushed`: the outcome of a push of the session's work,
/// asked for (`workspace/push`, `workspace/pull_request`) or automatic (the
/// session's `auto_push` setting, after a turn).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspacePushedData {
    /// The branch.
    pub branch: String,
    /// The commit made for it, as a full hash. Absent when there was
    /// nothing to commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// True when commits went to the remote.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub pushed: bool,
    /// True when the server did it by itself after a turn.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub automatic: bool,
    /// Why it failed, in a sentence, with the end of what `git` printed.
    /// Absent when it worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

open_enum! {
    /// Why `project.changed` was sent.
    pub enum ProjectChangeReason {
        /// The project was added.
        Added = "added",
        /// The project was removed (`removed` is true).
        Removed = "removed",
        /// A person trusted it (`project/trust`).
        Trusted = "trusted",
        /// A person withdrew trust (`project/trust`).
        Untrusted = "untrusted",
        /// The server withdrew trust because a turn changed the project's
        /// own configuration (`.agentcode/`). Trusting it again, after
        /// reviewing it, loads the files as they are then.
        Suspended = "suspended",
        /// The server withdrew trust because a turn was cut off (the server
        /// or its session stopped) before it could check whether the turn
        /// changed the project's own configuration.
        SuspendedUnchecked = "suspended_unchecked",
        /// It was archived or unarchived (`project/update`, or by use:
        /// `project/add` of its directory or `session/create` in it).
        Updated = "updated",
        /// Its position changed (`project/reorder`).
        Reordered = "reordered",
    }
}

impl Event {
    /// A durable session event.
    pub fn durable(session_id: SessionId, seq: u64, ts: Timestamp, payload: EventPayload) -> Self {
        Self {
            scope: EventScope::Session,
            session_id: Some(session_id),
            seq: Some(seq),
            ts,
            payload,
        }
    }

    /// An ephemeral session event.
    pub fn ephemeral(session_id: SessionId, ts: Timestamp, payload: EventPayload) -> Self {
        Self {
            scope: EventScope::Session,
            session_id: Some(session_id),
            seq: None,
            ts,
            payload,
        }
    }

    /// A server feed event.
    pub fn server(ts: Timestamp, payload: EventPayload) -> Self {
        Self {
            scope: EventScope::Server,
            session_id: None,
            seq: None,
            ts,
            payload,
        }
    }

    /// The event type, known or not.
    pub fn event_type(&self) -> &str {
        self.payload.tag()
    }
}
