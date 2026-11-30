//! `usage/*` (metrics.md section 1).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, DriverKind, ProjectId, SessionId, TurnId};
use crate::model::Usage;
use crate::open_enum;
use crate::timestamp::Timestamp;

open_enum! {
    /// How `usage/summary` groups rows.
    pub enum UsageGroupBy {
        /// By session.
        Session = "session",
        /// By project.
        Project = "project",
        /// By agent.
        Agent = "agent",
        /// By model.
        Model = "model",
        /// By calendar day in the server's local time zone.
        Day = "day",
    }
}

/// Restricts which usage rows count. Each member is absent for no
/// restriction; present members must all match.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageFilter {
    /// Only this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Only this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Only this agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    /// Only this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Params of `usage/summary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageSummaryParams {
    /// How to group.
    pub group_by: UsageGroupBy,
    /// Only rows whose turn started at or after this. Absent for no bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    /// Only rows whose turn started before this. Absent for no bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// Further restrictions. Absent for none.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub filter: Option<UsageFilter>,
}

/// Result of `usage/summary`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageSummaryResult {
    /// One group per key, largest cost first (then by key).
    pub groups: Vec<UsageGroup>,
    /// The sum over every group.
    pub total: UsageGroup,
}

/// Usage totalled over a set of rows, rewound turns included. Members are
/// sums over the rows that report them, except `context` (the latest value) and `billing` (the
/// common value, or `mixed`); `changes.files` is a sum of per-turn counts, so
/// a file touched in two turns counts twice. A member is absent when no row
/// reports it. A summed cost is `estimated` when any part of it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageGroup {
    /// The group key: an id for session, project and agent, a model id, or a
    /// `YYYY-MM-DD` day. Empty for the total.
    pub key: String,
    /// A display name for the key (session title, project or agent name).
    /// Absent when the key is its own name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Number of turns in the group (background rows not counted).
    pub turns: u64,
    /// The summed usage.
    pub usage: Usage,
}

/// Params of `usage/turns`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageTurnsParams {
    /// Only rows whose turn started at or after this. Absent for no bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    /// Only rows whose turn started before this. Absent for no bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// Further restrictions. Absent for none.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub filter: Option<UsageFilter>,
    /// Opaque cursor from a previous page. Absent for the first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Maximum rows to return. Absent for the server's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Result of `usage/turns`: newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageTurnsResult {
    /// This page.
    pub items: Vec<UsageRow>,
    /// Pass as `cursor` for the next page. Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// One usage row: a turn, or a background model call (metrics.md 1.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageRow {
    /// The turn. Absent for a background call outside any turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// The session.
    pub session_id: SessionId,
    /// The project.
    pub project_id: ProjectId,
    /// The agent.
    pub agent_id: AgentId,
    /// The driver kind.
    pub driver: DriverKind,
    /// The model. Absent when not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Why the model was called.
    pub purpose: UsagePurpose,
    /// When the turn or call started.
    pub started_at: Timestamp,
    /// The numbers.
    pub usage: Usage,
}

open_enum! {
    /// Why a usage row's model calls were made.
    pub enum UsagePurpose {
        /// A person's turn.
        Turn = "turn",
        /// Generating a session title.
        Title = "title",
        /// Compacting the context.
        Compaction = "compaction",
    }
}
