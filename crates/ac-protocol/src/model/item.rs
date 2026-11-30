//! Items: one thing inside a turn.
//!
//! [`ItemBody`] holds the kind-specific fields and is shared by the
//! client-facing [`Item`] and the driver-side [`crate::driver::DriverItem`],
//! so the two can never drift.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::{ItemId, TurnId};
use crate::model::content::{ContentBlock, ToolContent};
use crate::timestamp::Timestamp;
use crate::{open_enum, open_union};

/// One thing inside a turn: a message, reasoning, a tool call, a plan or a
/// notice. Common fields plus the fields of its `kind`.
///
/// The set of common fields (`id`, `turn_id`, `parent_id`, `status`,
/// `created_at`, `completed_at`) is closed for protocol version 1: new data
/// goes into the kind-specific bodies ([`ItemBody`]), so replacing the body
/// (`item.updated`) never loses a common field.
///
/// Who creates items: drivers never emit `user_message` items; the server
/// records one for each `turn/start` and one for each `turn/steer`.
/// Everything else comes from the driver, except notices the server creates
/// itself (such as `files_reverted`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    /// The item's id.
    pub id: ItemId,
    /// The turn the item belongs to. Always set: an item a driver emits while
    /// no turn is running is attached to the most recent turn that has not
    /// been rewound, so clients must accept `item.started` for a turn that has
    /// already completed; if no such turn exists, the server holds the item
    /// until the next turn starts and records it there. A
    /// notice the server creates between turns (such as `files_reverted`) is
    /// recorded when the next turn starts, in that turn.
    pub turn_id: TurnId,
    /// The enclosing item for items produced inside a subagent or a nested
    /// tool call (the `subagent` tool call that spawned them). Absent for
    /// top-level items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<ItemId>,
    /// Lifecycle state.
    pub status: ItemStatus,
    /// When the item started.
    pub created_at: Timestamp,
    /// When the item reached a final status. Absent while `in_progress`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<Timestamp>,
    /// The kind and its fields.
    #[serde(flatten)]
    pub body: ItemBody,
}

open_enum! {
    /// Lifecycle state of an item. An unknown status is treated as not final:
    /// the item may still change, and only `item.completed` settles it.
    #[default = InProgress]
    pub enum ItemStatus {
        /// Still being produced; deltas and updates may follow.
        InProgress = "in_progress",
        /// Finished normally.
        Completed = "completed",
        /// Finished with an error (for a tool call: the tool failed).
        Failed = "failed",
        /// Stopped before finishing, for example by an interrupt or a denied
        /// permission.
        Cancelled = "cancelled",
    }
}

impl ItemStatus {
    /// True for `completed`, `failed` and `cancelled`. False for
    /// `in_progress` and for an unknown status.
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

open_union! {
    /// The kind of an item and the fields that go with it.
    #[tag = "kind"]
    pub enum ItemBody {
        /// What the person sent.
        UserMessage = "user_message" (UserMessageItem),
        /// Text the agent wrote to the person.
        AgentMessage = "agent_message" (AgentMessageItem),
        /// The agent's reasoning, in full or summarised. Needs the `reasoning`
        /// capability.
        Reasoning = "reasoning" (ReasoningItem),
        /// A tool the agent ran.
        ToolCall = "tool_call" (ToolCallItem),
        /// The agent's plan. Needs the `plan` capability.
        Plan = "plan" (PlanItem),
        /// Something the person should know that is not agent output, for
        /// example a retry or a context compaction.
        Notice = "notice" (NoticeItem),
    }
}

/// Fields of a `user_message` item. The server records one for each
/// `turn/start` and each `turn/steer`; drivers never emit them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UserMessageItem {
    /// The content blocks as sent. In server-sent items, `image` blocks may
    /// have their `data` left out (see `ImageBlock`).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub content: Vec<ContentBlock>,
}

/// Fields of an `agent_message` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentMessageItem {
    /// The text, usually Markdown. While in progress, `item.delta` on the
    /// `text` channel appends to it.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub text: String,
}

/// Fields of a `reasoning` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReasoningItem {
    /// The reasoning text. While in progress, `item.delta` on the `text`
    /// channel appends to it.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub text: String,
    /// True when `text` is a summary rather than the full reasoning.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub summarized: bool,
}

/// Fields of a `tool_call` item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCallItem {
    /// Which tool.
    pub tool: ToolInfo,
    /// The tool's input as the agent gave it: any JSON. Absent when not
    /// known yet or not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    /// What the tool shows: text, diffs, terminal output. Empty until known.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub content: Vec<ToolContent>,
    /// Files the call touches, for jumping to them. Empty when none.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub locations: Vec<ToolLocation>,
}

/// Which tool a call uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolInfo {
    /// The tool's own name, for example `bash` or `github/create_issue`. For
    /// display only; clients render from `kind`.
    pub name: String,
    /// What sort of tool it is. Clients choose rendering from this.
    pub kind: ToolKind,
    /// A one-line human-readable description of this call, for example
    /// ``Run `cargo test` ``. Absent until known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

open_enum! {
    /// What sort of tool a call is. Clients choose rendering from this, never
    /// from the tool's name.
    pub enum ToolKind {
        /// Reads files.
        Read = "read",
        /// Creates or changes files.
        Edit = "edit",
        /// Deletes files.
        Delete = "delete",
        /// Moves or renames files.
        Move = "move",
        /// Searches files or code.
        Search = "search",
        /// Runs a command.
        Execute = "execute",
        /// Fetches from the network.
        Fetch = "fetch",
        /// Thinks or takes notes without side effects.
        Think = "think",
        /// Runs a subagent; its items carry this call as `parent_id`.
        Subagent = "subagent",
        /// A tool provided by an MCP server.
        Mcp = "mcp",
        /// Anything else.
        Other = "other",
    }
}

/// A file location a tool call touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolLocation {
    /// Absolute, or relative to the workspace root.
    pub path: String,
    /// 1-based line. Absent for the whole file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// Fields of a `plan` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanItem {
    /// The plan's steps, in order.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub entries: Vec<PlanEntry>,
}

/// One step of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanEntry {
    /// What the step is.
    pub text: String,
    /// How far along it is.
    pub status: PlanEntryStatus,
}

open_enum! {
    /// Progress of a plan step.
    pub enum PlanEntryStatus {
        /// Not started.
        Pending = "pending",
        /// Being worked on.
        InProgress = "in_progress",
        /// Done.
        Completed = "completed",
    }
}

/// Fields of a `notice` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoticeItem {
    /// How prominently to show it.
    pub level: NoticeLevel,
    /// What happened, for clients that react to specific notices.
    pub code: NoticeCode,
    /// A human-readable sentence.
    pub text: String,
}

open_enum! {
    /// How prominently a notice is shown.
    pub enum NoticeLevel {
        /// Informational.
        Info = "info",
        /// Something may need attention.
        Warning = "warning",
        /// Something went wrong.
        Error = "error",
    }
}

open_enum! {
    /// What a notice is about.
    pub enum NoticeCode {
        /// Older context was summarised to make room.
        Compaction = "compaction",
        /// A model call is being retried.
        Retry = "retry",
        /// A rate limit was hit or is close.
        RateLimit = "rate_limit",
        /// The provider served a different model than requested.
        ModelRerouted = "model_rerouted",
        /// Files were reverted without rewinding the conversation; the agent
        /// sees this at the start of the next turn. The server creates it and
        /// records it when the next turn starts, in that turn.
        FilesReverted = "files_reverted",
        /// Anything else.
        Other = "other",
    }
}

open_enum! {
    /// Which field of an item an `item.delta` appends to.
    pub enum DeltaChannel {
        /// `text` of an `agent_message` or `reasoning` item.
        Text = "text",
        /// `output` of the last `terminal` content block of a `tool_call`.
        Output = "output",
    }
}
