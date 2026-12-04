//! Serialisable driver types: items, requests, open params, probe reports,
//! descriptors, rate limits and errors.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ids::{AgentId, DriverKind};
use crate::model::{
    Billing, Capabilities, ConfigOption, ItemBody, ItemStatus, Liveness, ModelInfo, RequestBody,
    SessionConfig,
};
use crate::timestamp::Timestamp;
use crate::{open_enum, open_union};

/// An item as a driver reports it: the same kind-specific body as
/// [`crate::model::Item`], with driver-local ids. The server assigns the
/// item id, turn, timestamps and sequence numbers.
///
/// Drivers never emit `user_message` items (the server records those for
/// `turn/start` and `turn/steer`). An item emitted while no turn is running
/// is attached to the most recent turn that has not been rewound; if there is
/// none, the server holds it until the next turn starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverItem {
    /// Driver-local item id, unique within the driver session.
    pub id: String,
    /// Driver-local id of the enclosing item (subagents, nested tool
    /// calls). Absent for top-level items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Lifecycle state.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub status: ItemStatus,
    /// The kind and its fields.
    #[serde(flatten)]
    pub body: ItemBody,
}

impl DriverItem {
    /// Normalises the item of an `item_completed` event, which is final
    /// regardless of what it says: any status that is not a known final
    /// status (`in_progress`, an absent status, which reads as `in_progress`,
    /// or an unknown one) becomes `completed`. `completed`, `failed` and
    /// `cancelled` are kept. The server applies this to every
    /// `item_completed`.
    pub fn normalize_completed(&mut self) {
        if !self.status.is_final() {
            self.status = ItemStatus::Completed;
        }
    }
}

/// A request as a driver opens it: the same body as
/// [`crate::model::Request`], with driver-local ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverRequest {
    /// Driver-local request id, unique within the driver session. Named in
    /// `request/resolve` and `request_withdrawn`.
    pub id: String,
    /// Driver-local id of the tool call item this is about. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// Whether it survives the driver process dying.
    pub liveness: Liveness,
    /// The kind and its fields.
    #[serde(flatten)]
    pub body: RequestBody,
}

/// An opaque token a driver issues so a session can be reopened later (after
/// a restart, or as the result of a fork). Drivers may encode JSON in it; the
/// server stores it and hands it back unchanged.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct ResumeToken(pub String);

/// Static facts about a driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverDescriptor {
    /// The driver kind, as written in config (`driver = "..."`).
    pub kind: DriverKind,
    /// Display name, for example `Claude`.
    pub name: String,
    /// The driver's own version.
    pub version: String,
}

/// What a probe found about an agent's harness.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProbeReport {
    /// The harness is installed and can be started.
    pub installed: bool,
    /// The harness's version. Absent when not installed or not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Signed in or holding usable credentials. Absent when the driver
    /// cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authenticated: Option<bool>,
    /// How the account pays, when known (for example `subscription` for a
    /// ChatGPT sign-in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing: Option<Billing>,
    /// A sentence for the person, especially what to do when something is
    /// missing (for example "run `claude` and sign in there"). Absent when
    /// all is well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Models offered, as seen before any session exists. Empty when
    /// unknown. A session's `capabilities.config` is authoritative once it is
    /// open.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub models: Vec<ModelInfo>,
    /// Config options offered. Empty when unknown.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: Vec<ConfigOption>,
    /// Capabilities a session will have, as far as known before opening one.
    /// Absent when unknown.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub capabilities: Option<Capabilities>,
}

/// Everything a driver needs to open or resume a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenParams {
    /// The agent being run.
    pub agent_id: AgentId,
    /// The driver-specific settings from the agent's config entry or agent
    /// file (command, environment, config directory, ...). Opaque to the
    /// protocol; never contains credentials. Empty when none.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub agent_settings: Map<String, Value>,
    /// Absolute path the agent works in (project root or worktree).
    pub cwd: String,
    /// Reopen this session instead of starting a new one. Absent for a new
    /// session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<ResumeToken>,
    /// The initial configuration.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: SessionConfig,
    /// Text for the system prompt (an agent file's body), applied as the
    /// driver's `system_prompt` capability allows. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// MCP servers to pass through. Only for drivers declaring
    /// `mcp_passthrough`; empty otherwise.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub mcp_servers: Vec<McpServer>,
    /// Whether a person trusts the session's project, as the server's
    /// project trust stood when it opened this driver session (it fills
    /// this on every open, so the next open after trust changes sees the
    /// new value). Absent reads as `false`.
    ///
    /// A driver, or the harness it runs, that would load configuration,
    /// hooks, plugins, MCP servers or instructions from the project's own
    /// files (for example a `.claude/` or `.codex/` directory, or an
    /// instructions file, in `cwd` or the project root) must not do so when
    /// this is absent or `false`: those files come with the repository and
    /// can make the harness run its commands. Configuration that belongs to
    /// the person (in their home directory) is unaffected.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub project_trusted: bool,
    /// The session's title, when it was opened with one (a person gave
    /// it). A driver that can name sessions sends no `session_title` when
    /// this is present. Absent when the session has no title yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

open_union! {
    /// An MCP server definition passed to a driver, tagged by `transport`.
    /// Every transport has a `name`, unique within the session. A driver
    /// that meets a transport it does not know skips that server.
    #[tag = "transport"]
    pub enum McpServer {
        /// A server started as a child process speaking MCP on stdio.
        Stdio = "stdio" (McpStdioServer),
        /// A server reached over streamable HTTP.
        Http = "http" (McpHttpServer),
        /// A server reached over the older HTTP with server-sent events
        /// transport.
        Sse = "sse" (McpSseServer),
    }
}

impl McpServer {
    /// The server's name. For a transport this version does not know, its
    /// `name` field if it has one.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Stdio(s) => Some(&s.name),
            Self::Http(s) => Some(&s.name),
            Self::Sse(s) => Some(&s.name),
            Self::Unknown(u) => u.fields.get("name").and_then(Value::as_str),
        }
    }
}

/// Fields of a `stdio` MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpStdioServer {
    /// The server's name, unique within the session.
    pub name: String,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// Extra environment variables.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub env: BTreeMap<String, String>,
    /// Working directory. Absent for the session's `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Fields of an `http` (streamable HTTP) MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpHttpServer {
    /// The server's name, unique within the session.
    pub name: String,
    /// The endpoint URL.
    pub url: String,
    /// Extra HTTP headers.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub headers: BTreeMap<String, String>,
}

/// Fields of an `sse` (HTTP with server-sent events) MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpSseServer {
    /// The server's name, unique within the session.
    pub name: String,
    /// The SSE endpoint URL.
    pub url: String,
    /// Extra HTTP headers.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub headers: BTreeMap<String, String>,
}

/// An agent's rate-limit state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RateLimitInfo {
    /// Where the agent stands.
    pub status: RateLimitStatus,
    /// Which limit, in the harness's words, for example `five_hour`. Absent
    /// when not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    /// Share of the limit used, from 0 to 1. Absent when not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_fraction: Option<f64>,
    /// When the limit resets. Absent when not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<Timestamp>,
    /// The harness's own message. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

open_enum! {
    /// Where an agent stands against a rate limit.
    pub enum RateLimitStatus {
        /// Within the limit.
        Allowed = "allowed",
        /// Close to the limit.
        Warning = "warning",
        /// Over the limit; requests are refused until it resets.
        Rejected = "rejected",
    }
}
