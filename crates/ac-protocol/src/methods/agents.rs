//! `agent/*` and the `project/*` methods that list, add and remove projects
//! (trust and configuration are in [`super::project`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, ProjectId};
use crate::model::{AgentInfo, Project};

/// Params of `agent/list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentListParams {
    /// Also list the agents this project's own files (`.agentcode/`) define,
    /// when the project is trusted. Those carry `origin: project` and take
    /// the place of an agent with the same id in this result only; the
    /// server-wide list is unchanged. An untrusted project adds nothing.
    /// An unknown project is `not_found`. Absent: the built-in and
    /// user-configured agents only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
}

/// Result of `agent/list`. Not paged: the list is short.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentListResult {
    /// Every configured agent, built-in ones first, then by id.
    pub agents: Vec<AgentInfo>,
}

/// Params of `agent/probe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentProbeParams {
    /// The agent to re-check.
    pub agent_id: AgentId,
    /// Look the agent up as `agent/list` with this `project_id` would: an
    /// agent defined by this trusted project's own files is found, and takes
    /// the place of an agent with the same id. An unknown project is
    /// `not_found`. Absent: the built-in and user-configured agents only.
    ///
    /// Probing an agent whose `origin` is `project` starts a program the
    /// project's files name, so it needs the `operate` scope as well as
    /// `read`; a connection without it gets `forbidden`. Probing any other
    /// agent needs `read` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
}

/// Result of `agent/probe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentProbeResult {
    /// The agent with its fresh probe result. An `agent.changed` event
    /// follows on the server feed if anything changed.
    pub agent: AgentInfo,
}

/// Params of `project/list`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectListParams {}

/// Result of `project/list`. Not paged: the list is short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectListResult {
    /// Every project, by name.
    pub projects: Vec<Project>,
}

/// Params of `project/add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectAddParams {
    /// Absolute path of an existing directory on the server's machine. Adding
    /// a root that is already a project returns that project.
    pub root: String,
    /// Display name. Absent for the root's last path component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectAddResult {
    /// The project.
    pub project: Project,
}

/// Params of `project/remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRemoveParams {
    /// The project to forget. Fails with `conflict` while it still has
    /// sessions; delete them first. Files are never touched.
    pub project_id: ProjectId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/remove`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRemoveResult {}
