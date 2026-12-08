//! `initialize`, `ping`, `server/*` and `telemetry/*`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::ServerId;
use crate::model::{ClientInfo, Scope};
use crate::open_enum;
use crate::timestamp::Timestamp;

/// Params of `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InitializeParams {
    /// The highest protocol version the client speaks. The server answers
    /// with the lower of its own and this.
    pub protocol: u32,
    /// Who the client is.
    pub client: ClientInfo,
    /// The access token (it starts with `act_`). Omitted on a Unix socket and
    /// over SSH, where the transport authenticates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// What the client can do for the server (reserved; none are required in
    /// version 1).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub capabilities: ClientCapabilities,
}

/// Capabilities a client advertises (protocol.md section 9, reserved).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClientCapabilities {
    /// Editor integrations. Absent when the client is not an editor or offers
    /// none.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub editor: Option<EditorCapabilities>,
}

/// Editor capabilities (reserved).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditorCapabilities {
    /// `editor.context`: the server may send `editor/context` to read the
    /// selection, open buffers and diagnostics.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub context: bool,
    /// `editor.fs`: the server may send `editor/read` and `editor/write` so
    /// reads see unsaved buffers and writes land in them.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub fs: bool,
}

/// Result of `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InitializeResult {
    /// The protocol version both sides will speak.
    pub protocol: u32,
    /// Who the server is.
    pub server: ServerIdentity,
    /// What this connection may do.
    pub scopes: Vec<Scope>,
    /// Optional server features.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub capabilities: ServerCapabilities,
}

/// A server's identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerIdentity {
    /// Stable id of this server installation.
    pub id: ServerId,
    /// A human-readable name, by default the host name.
    pub name: String,
    /// The server's software version.
    pub version: String,
    /// When the server's program was built. Two builds of one version
    /// differ in this, so a client that can start a server itself can tell
    /// that the one running is older than the program it would start.
    /// Absent when the build does not say, and on servers from before this
    /// member; such a client treats absent as older.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<Timestamp>,
}

/// Optional server features, advertised so clients never infer them from a
/// version.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerCapabilities {
    /// Workspace features.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub workspace: WorkspaceCapabilities,
    /// What the server can do to make a project (`project/create`).
    /// Absent when nothing, and from older servers.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "ProjectCapabilities::is_none"
    )]
    pub projects: ProjectCapabilities,
    /// The server relays other machines (`machine/*`): their projects and
    /// sessions are listed beside its own and calls for them are passed
    /// on.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub machines: bool,
}

/// What a server can do to make a project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectCapabilities {
    /// `project/create` is there: a project can be made from a name (a new
    /// directory, with a git repository unless asked otherwise) or from a
    /// repository's URL (a clone).
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub create: bool,
    /// The `gh` program was found on the server's machine, so
    /// `project/create` can make a GitHub repository for a new project and
    /// `workspace/pull_request` can open a pull request. Whether `gh` is
    /// signed in is not checked until it is used.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub github: bool,
}

impl ProjectCapabilities {
    /// True when no feature is on.
    pub fn is_none(&self) -> bool {
        !self.create && !self.github
    }
}

/// Workspace features of a server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceCapabilities {
    /// Checkpoints are taken around turns (git is available).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub checkpoints: bool,
    /// Sessions can use git worktrees.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub worktrees: bool,
    /// `workspace/status` and `workspace/push` are there: a session's work
    /// can be committed and pushed to its project's remote.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub push: bool,
}

/// Params of `ping`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PingParams {}

/// Result of `ping`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PingResult {}

/// Params of `server/info`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerInfoParams {}

/// Result of `server/info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerInfoResult {
    /// Who the server is.
    pub server: ServerIdentity,
    /// The highest protocol version it speaks.
    pub protocol: u32,
    /// Absolute path of the data directory (database, logs).
    pub data_dir: String,
    /// Absolute path of the configuration directory.
    pub config_dir: String,
    /// The transports it listens on.
    pub transports: Vec<TransportInfo>,
    /// When the server process started.
    pub started_at: Timestamp,
}

/// One transport a server listens on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TransportInfo {
    /// Which transport.
    pub kind: TransportKind,
    /// Where: a socket path or a `host:port`.
    pub address: String,
    /// True when TLS is on (WebSocket only).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub tls: bool,
}

open_enum! {
    /// A transport kind.
    pub enum TransportKind {
        /// Unix domain socket.
        Unix = "unix",
        /// WebSocket at `/ws`.
        Websocket = "websocket",
        /// stdio (a bridge or SSH session).
        Stdio = "stdio",
    }
}

/// Params of `server/subscribe`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerSubscribeParams {}

/// Result of `server/subscribe`: empty. `server` scope events follow. List
/// sessions, agents and projects after subscribing so nothing is missed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerSubscribeResult {}

/// Params of `server/unsubscribe`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerUnsubscribeParams {}

/// Result of `server/unsubscribe`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerUnsubscribeResult {}

/// Params of `telemetry/status`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryStatusParams {}

/// Result of `telemetry/status`, `telemetry/set` and `telemetry/reset_id`
/// (metrics.md section 2.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryStatusResult {
    /// True when reports are being collected and sent.
    pub enabled: bool,
    /// Why it is on or off, as a sentence, for example "forced off by
    /// DO_NOT_TRACK=1".
    pub reason: String,
    /// Where reports go. Absent when no endpoint is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// When the last report was sent. Absent if never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report_at: Option<Timestamp>,
    /// Further status from the telemetry component, opaque to the protocol.
    /// Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

/// Params of `telemetry/preview`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryPreviewParams {}

/// Result of `telemetry/preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryPreviewResult {
    /// Exactly the JSON document the next report would contain. Its shape is
    /// defined by `ac-telemetry` (metrics.md section 2.3), opaque here.
    pub report: Value,
}

/// Params of `telemetry/log`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryLogParams {
    /// Opaque cursor from a previous page. Absent for the newest page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Maximum entries to return. Absent for the server's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Result of `telemetry/log`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryLogResult {
    /// Reports sent, newest first.
    pub items: Vec<TelemetryLogEntry>,
    /// Pass as `cursor` for older entries. Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// One sent telemetry report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryLogEntry {
    /// When it was sent.
    pub sent_at: Timestamp,
    /// The report exactly as sent. Opaque here.
    pub report: Value,
}

/// Params of `telemetry/set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetrySetParams {
    /// Turn reports on or off.
    pub enabled: bool,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Params of `telemetry/reset_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetryResetIdParams {
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}
