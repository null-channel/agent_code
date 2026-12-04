//! `session/*` methods except subscribe and paging, which are in
//! [`crate::sync`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, ProjectId, SessionId, TurnId};
use crate::model::{
    ConfigEffect, ConfigValue, Session, SessionConfig, SessionStatus, SessionSummary, WorkspaceSpec,
};

pub use crate::sync::{
    SessionItemParams, SessionItemResult, SessionItemsParams, SessionItemsResult,
    SessionSubscribeParams, SessionSubscribeResult, SessionUnsubscribeParams,
    SessionUnsubscribeResult,
};

/// Params of `session/list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionListParams {
    /// Opaque cursor from a previous page. Absent for the first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Maximum sessions to return. Absent for the server's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Only sessions in this project. Absent for all projects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Only sessions with one of these statuses. Absent for any status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Vec<SessionStatus>>,
    /// Include archived sessions. Absent or `false` to leave them out.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub include_archived: bool,
}

/// Result of `session/list`: newest activity first (`updated_at`
/// descending).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionListResult {
    /// This page.
    pub items: Vec<SessionSummary>,
    /// Pass as `cursor` for the next page. Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Params of `session/create`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionCreateParams {
    /// The project to work in. Creating a session in an archived project
    /// unarchives it (a `project.changed` event with reason `updated`
    /// follows on the server feed).
    pub project_id: ProjectId,
    /// The agent to run.
    pub agent_id: AgentId,
    /// Where to work. Absent for in place.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub workspace: Option<WorkspaceSpec>,
    /// Initial configuration. Absent members use the agent's defaults.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub config: Option<SessionConfig>,
    /// A title. Absent to generate one later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `session/create`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionCreateResult {
    /// The new session.
    pub session: Session,
}

/// Params of `session/get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionGetParams {
    /// The session.
    pub session_id: SessionId,
}

/// Result of `session/get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionGetResult {
    /// The session, without its items.
    pub session: Session,
}

/// Params of `session/update`. Absent members are unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionUpdateParams {
    /// The session.
    pub session_id: SessionId,
    /// New title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New archived flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `session/update`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionUpdateResult {
    /// The updated session.
    pub session: Session,
}

/// Params of `session/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionDeleteParams {
    /// The session. A running turn is interrupted first. Its worktree, if
    /// any, is removed.
    pub session_id: SessionId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `session/delete`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionDeleteResult {}

/// Params of `session/fork`. Needs the `fork` capability. The new session's
/// `forked_from` names the original and the turn. Forking at a rewound turn
/// is `invalid_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionForkParams {
    /// The session to fork.
    pub session_id: SessionId,
    /// The new session contains this turn and everything before it. Absent
    /// for the latest completed turn that has not been rewound. A rewound
    /// turn gives `invalid_state`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// Title of the new session. Absent to derive one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where the new session works. Absent for the same mode as the
    /// original.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub workspace: Option<WorkspaceSpec>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `session/fork`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionForkResult {
    /// The new session.
    pub session: Session,
}

/// Params of `session/set_config`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSetConfigParams {
    /// The session.
    pub session_id: SessionId,
    /// `model`, `effort`, `permission_mode`, or a driver-defined
    /// `ConfigOption.key`, as listed in the session's `capabilities.config`
    /// (authoritative for what can be set now). A value the driver does not
    /// offer gives `unsupported` with `data.capability` `config` (or
    /// `permission_mode`).
    pub key: String,
    /// The new value: a string for the three shared keys.
    pub value: ConfigValue,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `session/set_config`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSetConfigResult {
    /// When the change takes effect.
    pub effect: ConfigEffect,
    /// The session's configuration after the change.
    pub config: SessionConfig,
}
