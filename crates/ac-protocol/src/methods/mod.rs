//! Client-to-server methods (protocol.md section 6).
//!
//! Every method has a marker type implementing [`Method`] (name, params
//! type, result type) and [`ClientMethod`] (scope, mutating, allowed before
//! `initialize`). [`CLIENT_METHODS`] is the same information as data, and
//! [`ClientCall`] parses an incoming request into a typed enum a server can
//! `match` on exhaustively.
//!
//! Naming: method `session/create` has marker [`SessionCreate`], params
//! [`SessionCreateParams`] and result [`SessionCreateResult`].
//!
//! Mutating methods carry an optional `idempotency_key` in their params (see
//! [`Idempotent`] for the rules).
//!
//! Optional params: in every method's params (client and driver protocol), a
//! field that has a default is optional in the schema and in TypeScript, so
//! a caller can write `session/list {}`. Absent, `null` and `[]` params are
//! all read as `{}`.

pub mod agents;
pub mod auth;
pub mod machine;
pub mod project;
pub mod push;
pub mod server;
pub mod session;
pub mod turn;
pub mod usage;
pub mod workspace;

pub use agents::*;
pub use auth::*;
pub use machine::*;
pub use project::*;
pub use push::*;
pub use server::*;
pub use session::*;
pub use turn::*;
pub use usage::*;
pub use workspace::*;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::error::ErrorObject;
use crate::jsonrpc::{RpcId, RpcRequest, parse_params};
use crate::model::RequiredScope;

/// A JSON-RPC method: its name and its params and result types.
pub trait Method {
    /// The method name on the wire.
    const NAME: &'static str;
    /// The params type.
    type Params: Serialize + DeserializeOwned + JsonSchema;
    /// The result type.
    type Result: Serialize + DeserializeOwned + JsonSchema;
}

/// The extra facts the client protocol needs about a method.
pub trait ClientMethod: Method {
    /// What the connection needs to call it.
    const SCOPE: RequiredScope;
    /// True when it changes state; its params then carry `idempotency_key`.
    const MUTATING: bool;
    /// True when it may be the first message on a connection.
    const BEFORE_INITIALIZE: bool;
}

/// Params that may carry an idempotency key. Implemented for every method's
/// params; only mutating methods return `Some`.
///
/// Rules the server follows:
///
/// - A key is unique across the server, not per connection or session.
/// - The server remembers keys for at least 24 hours.
/// - A repeat with the same key and the same method and params returns the
///   first result (or the first error) without acting again, even from
///   another connection.
/// - The same key with a different method or different params is
///   `invalid_params` (`data.field` `idempotency_key`).
pub trait Idempotent {
    /// The caller's idempotency key, if given.
    fn idempotency_key(&self) -> Option<&str>;
}

/// One row of the client method table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MethodInfo {
    /// The method name.
    pub name: &'static str,
    /// What the connection needs to call it.
    pub scope: RequiredScope,
    /// True when it changes state and accepts `idempotency_key`.
    pub mutating: bool,
    /// True when it may be called before `initialize`.
    pub before_initialize: bool,
    /// The params type name (also its JSON Schema definition name).
    pub params: &'static str,
    /// The result type name (also its JSON Schema definition name).
    pub result: &'static str,
    /// What the method does.
    pub doc: &'static str,
}

impl Serialize for MethodInfo {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("MethodInfo", 7)?;
        st.serialize_field("name", self.name)?;
        st.serialize_field("scope", &self.scope)?;
        st.serialize_field("mutating", &self.mutating)?;
        st.serialize_field("before_initialize", &self.before_initialize)?;
        st.serialize_field("params", self.params)?;
        st.serialize_field("result", self.result)?;
        st.serialize_field(
            "doc",
            &crate::open::join_doc(&self.doc.lines().collect::<Vec<_>>()),
        )?;
        st.end()
    }
}

/// Builds a typed request for method `M`.
pub fn request<M: Method>(id: RpcId, params: &M::Params) -> Result<RpcRequest, serde_json::Error> {
    Ok(RpcRequest::new(
        id,
        M::NAME,
        Some(serde_json::to_value(params)?),
    ))
}

/// Looks up a client method by name.
pub fn client_method(name: &str) -> Option<&'static MethodInfo> {
    CLIENT_METHODS.iter().find(|m| m.name == name)
}

macro_rules! client_methods {
    ($(
        $(#[doc = $doc:literal])*
        $marker:ident = $name:literal as $konst:ident,
            scope $scope:ident, mutating $mutating:tt, pre_init $pre:literal,
            $params:ident => $result:ident;
    )+) => {
        $(
            $(#[doc = $doc])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $marker;

            impl Method for $marker {
                const NAME: &'static str = $name;
                type Params = $params;
                type Result = $result;
            }

            impl ClientMethod for $marker {
                const SCOPE: RequiredScope = RequiredScope::$scope;
                const MUTATING: bool = $mutating;
                const BEFORE_INITIALIZE: bool = $pre;
            }

            client_methods!(@idem $mutating $params);
        )+

        /// Method name constants.
        pub mod names {
            $(
                #[doc = concat!("`", $name, "`")]
                pub const $konst: &str = $name;
            )+
        }

        /// The client method table, in protocol.md order.
        pub const CLIENT_METHODS: &[MethodInfo] = &[
            $( MethodInfo {
                name: $name,
                scope: RequiredScope::$scope,
                mutating: $mutating,
                before_initialize: $pre,
                params: stringify!($params),
                result: stringify!($result),
                doc: concat!($($doc, "\n"),*),
            }, )+
        ];

        /// A parsed client request: one variant per method, holding its
        /// params. A server dispatches with an exhaustive `match`.
        #[derive(Debug, Clone, PartialEq)]
        pub enum ClientCall {
            $(
                #[doc = concat!("`", $name, "`")]
                $marker($params),
            )+
        }

        impl ClientCall {
            /// Parses a method name and its params. Unknown methods give
            /// `method_not_found`; bad params give `invalid_params`.
            pub fn parse(method: &str, params: Option<Value>) -> Result<Self, ErrorObject> {
                match method {
                    $( $name => parse_params(params).map(Self::$marker), )+
                    _ => Err(ErrorObject::method_not_found(method)),
                }
            }

            /// The method name.
            pub fn method(&self) -> &'static str {
                match self {
                    $( Self::$marker(_) => $name, )+
                }
            }

            /// The method's table row.
            pub fn info(&self) -> &'static MethodInfo {
                let name = self.method();
                // Every variant has a row: both come from the same macro input.
                CLIENT_METHODS.iter().find(|m| m.name == name).unwrap_or(&CLIENT_METHODS[0])
            }

            /// The idempotency key, for mutating methods that were given one.
            pub fn idempotency_key(&self) -> Option<&str> {
                match self {
                    $( Self::$marker(p) => p.idempotency_key(), )+
                }
            }
        }

        /// Registers every params and result type with a schema generator.
        pub(crate) fn register_client_schemas(g: &mut schemars::SchemaGenerator) {
            $(
                g.subschema_for::<$params>();
                g.subschema_for::<$result>();
            )+
        }
    };
    (@idem true $params:ident) => {
        impl Idempotent for $params {
            fn idempotency_key(&self) -> Option<&str> {
                self.idempotency_key.as_deref()
            }
        }
    };
    (@idem false $params:ident) => {
        impl Idempotent for $params {
            fn idempotency_key(&self) -> Option<&str> {
                None
            }
        }
    };
}

client_methods! {
    /// Handshake and authentication. Must be the first message.
    Initialize = "initialize" as INITIALIZE,
        scope None, mutating false, pre_init true, InitializeParams => InitializeResult;
    /// Liveness check.
    Ping = "ping" as PING,
        scope Any, mutating false, pre_init false, PingParams => PingResult;
    /// Version, data paths, enabled transports.
    ServerInfo = "server/info" as SERVER_INFO,
        scope Read, mutating false, pre_init false, ServerInfoParams => ServerInfoResult;
    /// Start the server-wide feed of `server` scope events.
    ServerSubscribe = "server/subscribe" as SERVER_SUBSCRIBE,
        scope Read, mutating false, pre_init false, ServerSubscribeParams => ServerSubscribeResult;
    /// Stop the server-wide feed.
    ServerUnsubscribe = "server/unsubscribe" as SERVER_UNSUBSCRIBE,
        scope Read, mutating false, pre_init false, ServerUnsubscribeParams => ServerUnsubscribeResult;
    /// Agents with driver, availability, models, config options, capabilities.
    AgentList = "agent/list" as AGENT_LIST,
        scope Read, mutating false, pre_init false, AgentListParams => AgentListResult;
    /// Re-check one agent: installed, version, authenticated. Probing an
    /// agent a project's own files define (`origin` `project`, found with
    /// `project_id`) starts that project's program, so it also needs the
    /// `operate` scope; without it the call is `forbidden`.
    AgentProbe = "agent/probe" as AGENT_PROBE,
        scope Read, mutating false, pre_init false, AgentProbeParams => AgentProbeResult;
    /// List project roots, archived ones included: by position, then by
    /// name.
    ProjectList = "project/list" as PROJECT_LIST,
        scope Read, mutating false, pre_init false, ProjectListParams => ProjectListResult;
    /// Add a project root (`~/` allowed). Adding an archived project's
    /// directory unarchives it.
    ProjectAdd = "project/add" as PROJECT_ADD,
        scope Operate, mutating true, pre_init false, ProjectAddParams => ProjectAddResult;
    /// Remove a project root. Files are not touched.
    ProjectRemove = "project/remove" as PROJECT_REMOVE,
        scope Operate, mutating true, pre_init false, ProjectRemoveParams => ProjectRemoveResult;
    /// Archive or unarchive a project.
    ProjectUpdate = "project/update" as PROJECT_UPDATE,
        scope Operate, mutating true, pre_init false, ProjectUpdateParams => ProjectUpdateResult;
    /// Put projects in a new order; returns every project in it.
    ProjectReorder = "project/reorder" as PROJECT_REORDER,
        scope Operate, mutating true, pre_init false, ProjectReorderParams => ProjectReorderResult;
    /// Directories on the server's machine matching a typed path, for adding
    /// a project. Changes nothing.
    ProjectBrowse = "project/browse" as PROJECT_BROWSE,
        scope Operate, mutating false, pre_init false, ProjectBrowseParams => ProjectBrowseResult;
    /// Make a project from a name (a new directory, with a repository
    /// unless asked otherwise) or from a repository's URL (a clone).
    ProjectCreate = "project/create" as PROJECT_CREATE,
        scope Operate, mutating true, pre_init false, ProjectCreateParams => ProjectCreateResult;
    /// Mark a project trusted, so its `.agentcode/` files are loaded, or
    /// untrusted again.
    ProjectTrust = "project/trust" as PROJECT_TRUST,
        scope Admin, mutating true, pre_init false, ProjectTrustParams => ProjectTrustResult;
    /// What trusting a project would load, read without loading anything.
    ProjectConfig = "project/config" as PROJECT_CONFIG,
        scope Read, mutating false, pre_init false, ProjectConfigParams => ProjectConfigResult;
    /// List sessions, paged, filtered by project and status.
    SessionList = "session/list" as SESSION_LIST,
        scope Read, mutating false, pre_init false, SessionListParams => SessionListResult;
    /// Create a session. In an archived project, unarchives the project.
    SessionCreate = "session/create" as SESSION_CREATE,
        scope Operate, mutating true, pre_init false, SessionCreateParams => SessionCreateResult;
    /// One session without its items.
    SessionGet = "session/get" as SESSION_GET,
        scope Read, mutating false, pre_init false, SessionGetParams => SessionGetResult;
    /// Change a session's title or archived flag.
    SessionUpdate = "session/update" as SESSION_UPDATE,
        scope Operate, mutating true, pre_init false, SessionUpdateParams => SessionUpdateResult;
    /// Remove a session and its worktree, if any.
    SessionDelete = "session/delete" as SESSION_DELETE,
        scope Operate, mutating true, pre_init false, SessionDeleteParams => SessionDeleteResult;
    /// New session from a turn. Needs the `fork` capability.
    SessionFork = "session/fork" as SESSION_FORK,
        scope Operate, mutating true, pre_init false, SessionForkParams => SessionForkResult;
    /// Set model, effort, permission mode or a driver-defined option.
    SessionSetConfig = "session/set_config" as SESSION_SET_CONFIG,
        scope Operate, mutating true, pre_init false, SessionSetConfigParams => SessionSetConfigResult;
    /// Snapshot or replay, then live events.
    SessionSubscribe = "session/subscribe" as SESSION_SUBSCRIBE,
        scope Read, mutating false, pre_init false, SessionSubscribeParams => SessionSubscribeResult;
    /// Stop receiving a session's events.
    SessionUnsubscribe = "session/unsubscribe" as SESSION_UNSUBSCRIBE,
        scope Read, mutating false, pre_init false, SessionUnsubscribeParams => SessionUnsubscribeResult;
    /// Page older turns and items.
    SessionItems = "session/items" as SESSION_ITEMS,
        scope Read, mutating false, pre_init false, SessionItemsParams => SessionItemsResult;
    /// One item in full, for example one whose image data a snapshot left out.
    SessionItem = "session/item" as SESSION_ITEM,
        scope Read, mutating false, pre_init false, SessionItemParams => SessionItemResult;
    /// Start a turn. `conflict` if a turn is running.
    TurnStart = "turn/start" as TURN_START,
        scope Operate, mutating true, pre_init false, TurnStartParams => TurnStartResult;
    /// Add input to the running turn. Needs the `steer` capability.
    TurnSteer = "turn/steer" as TURN_STEER,
        scope Operate, mutating true, pre_init false, TurnSteerParams => TurnSteerResult;
    /// Ask the agent to stop; the turn ends with `stop_reason: interrupted`.
    TurnInterrupt = "turn/interrupt" as TURN_INTERRUPT,
        scope Operate, mutating true, pre_init false, TurnInterruptParams => TurnInterruptResult;
    /// Answer a permission or question request.
    RequestRespond = "request/respond" as REQUEST_RESPOND,
        scope Operate, mutating true, pre_init false, RequestRespondParams => RequestRespondResult;
    /// Per-file diffs between two points.
    WorkspaceDiff = "workspace/diff" as WORKSPACE_DIFF,
        scope Read, mutating false, pre_init false, WorkspaceDiffParams => WorkspaceDiffResult;
    /// Revert files, and the conversation where the driver can rewind.
    WorkspaceRevert = "workspace/revert" as WORKSPACE_REVERT,
        scope Operate, mutating true, pre_init false, WorkspaceRevertParams => WorkspaceRevertResult;
    /// Where a session's work stands against its project's remote.
    WorkspaceStatus = "workspace/status" as WORKSPACE_STATUS,
        scope Read, mutating false, pre_init false, WorkspaceStatusParams => WorkspaceStatusResult;
    /// Commit a session's work and push its branch to the remote.
    WorkspacePush = "workspace/push" as WORKSPACE_PUSH,
        scope Operate, mutating true, pre_init false, WorkspacePushParams => WorkspacePushResult;
    /// Push a session's work and open a pull request for its branch.
    WorkspacePullRequest = "workspace/pull_request" as WORKSPACE_PULL_REQUEST,
        scope Operate, mutating true, pre_init false, WorkspacePullRequestParams => WorkspacePullRequestResult;
    /// List a directory under a project or worktree root.
    FsList = "fs/list" as FS_LIST,
        scope Read, mutating false, pre_init false, FsListParams => FsListResult;
    /// Read a file under a project or worktree root.
    FsRead = "fs/read" as FS_READ,
        scope Read, mutating false, pre_init false, FsReadParams => FsReadResult;
    /// Search file names or contents under a project or worktree root.
    FsSearch = "fs/search" as FS_SEARCH,
        scope Read, mutating false, pre_init false, FsSearchParams => FsSearchResult;
    /// The other machines this server relays.
    MachineList = "machine/list" as MACHINE_LIST,
        scope Read, mutating false, pre_init false, MachineListParams => MachineListResult;
    /// Relay another machine's server, reached over SSH.
    MachineAdd = "machine/add" as MACHINE_ADD,
        scope Admin, mutating true, pre_init false, MachineAddParams => MachineAddResult;
    /// Stop relaying a machine. Nothing on that machine changes.
    MachineRemove = "machine/remove" as MACHINE_REMOVE,
        scope Admin, mutating true, pre_init false, MachineRemoveParams => MachineRemoveResult;
    /// Try a machine that is not connected again now.
    MachineConnect = "machine/connect" as MACHINE_CONNECT,
        scope Operate, mutating true, pre_init false, MachineConnectParams => MachineConnectResult;
    /// Usage totals grouped by session, project, agent, model or day.
    UsageSummary = "usage/summary" as USAGE_SUMMARY,
        scope Read, mutating false, pre_init false, UsageSummaryParams => UsageSummaryResult;
    /// The per-turn rows behind a summary, paged.
    UsageTurns = "usage/turns" as USAGE_TURNS,
        scope Read, mutating false, pre_init false, UsageTurnsParams => UsageTurnsResult;
    /// Whether telemetry is on, why, endpoint, last report time.
    TelemetryStatus = "telemetry/status" as TELEMETRY_STATUS,
        scope Read, mutating false, pre_init false, TelemetryStatusParams => TelemetryStatusResult;
    /// Exactly the JSON the next report would contain.
    TelemetryPreview = "telemetry/preview" as TELEMETRY_PREVIEW,
        scope Read, mutating false, pre_init false, TelemetryPreviewParams => TelemetryPreviewResult;
    /// Every report sent from this server.
    TelemetryLog = "telemetry/log" as TELEMETRY_LOG,
        scope Read, mutating false, pre_init false, TelemetryLogParams => TelemetryLogResult;
    /// Turn telemetry on or off.
    TelemetrySet = "telemetry/set" as TELEMETRY_SET,
        scope Admin, mutating true, pre_init false, TelemetrySetParams => TelemetryStatusResult;
    /// Replace the random install id.
    TelemetryResetId = "telemetry/reset_id" as TELEMETRY_RESET_ID,
        scope Admin, mutating true, pre_init false, TelemetryResetIdParams => TelemetryStatusResult;
    /// Create a token. The secret is returned once.
    AuthTokenCreate = "auth/token/create" as AUTH_TOKEN_CREATE,
        scope Admin, mutating true, pre_init false, AuthTokenCreateParams => AuthTokenCreateResult;
    /// List tokens (metadata only).
    AuthTokenList = "auth/token/list" as AUTH_TOKEN_LIST,
        scope Admin, mutating false, pre_init false, AuthTokenListParams => AuthTokenListResult;
    /// Revoke a token.
    AuthTokenRevoke = "auth/token/revoke" as AUTH_TOKEN_REVOKE,
        scope Admin, mutating true, pre_init false, AuthTokenRevokeParams => AuthTokenRevokeResult;
    /// Mint a one-time pairing code.
    AuthPairStart = "auth/pair/start" as AUTH_PAIR_START,
        scope Admin, mutating true, pre_init false, AuthPairStartParams => AuthPairStartResult;
    /// Exchange a pairing code for a token. Allowed before `initialize`.
    AuthPairRedeem = "auth/pair/redeem" as AUTH_PAIR_REDEEM,
        scope None, mutating true, pre_init true, AuthPairRedeemParams => AuthTokenCreateResult;
}
