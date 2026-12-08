//! The stdio driver protocol (agents.md section 6).
//!
//! An out-of-process driver reads and writes line-delimited JSON-RPC 2.0 on
//! stdio (framed with [`crate::framing`]). The host calls the methods below;
//! the driver answers, and sends `driver/event` notifications. One driver
//! process serves many sessions, so every session call names the session.
//! The host chooses the session id in `session/open`, so events emitted
//! while opening already carry it.
//!
//! A failed call returns a JSON-RPC error built with
//! [`DriverError::to_error_object`](crate::driver::DriverError::to_error_object).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::driver::events::DriverEvent;
use crate::driver::types::{DriverDescriptor, OpenParams, ProbeReport, ResumeToken};
use crate::error::ErrorObject;
use crate::ids::AgentId;
use crate::jsonrpc::parse_params;
use crate::methods::Method;
use crate::model::{
    Capabilities, ConfigEffect, ConfigValue, ContentBlock, Resolution, SessionConfig,
};

/// The stdio driver protocol version.
pub const DRIVER_PROTOCOL_VERSION: u32 = 1;

/// The notification a driver sends for each event.
pub const DRIVER_EVENT_METHOD: &str = "driver/event";

/// One row of the driver method table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverMethodInfo {
    /// The method name.
    pub name: &'static str,
    /// The params type name (also its JSON Schema definition name).
    pub params: &'static str,
    /// The result type name (also its JSON Schema definition name).
    pub result: &'static str,
    /// What it does.
    pub doc: &'static str,
}

impl Serialize for DriverMethodInfo {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("DriverMethodInfo", 5)?;
        st.serialize_field("name", self.name)?;
        st.serialize_field("direction", "host_to_driver")?;
        st.serialize_field("params", self.params)?;
        st.serialize_field("result", self.result)?;
        st.serialize_field(
            "doc",
            &crate::open::join_doc(&self.doc.lines().collect::<Vec<_>>()),
        )?;
        st.end()
    }
}

macro_rules! driver_methods {
    ($(
        $(#[doc = $doc:literal])*
        $marker:ident = $name:literal as $konst:ident, $params:ident => $result:ident;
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
        )+

        /// Driver method name constants.
        pub mod names {
            $(
                #[doc = concat!("`", $name, "`")]
                pub const $konst: &str = $name;
            )+
            /// `driver/event`
            pub const DRIVER_EVENT: &str = super::DRIVER_EVENT_METHOD;
        }

        /// The host-to-driver method table.
        pub const DRIVER_METHODS: &[DriverMethodInfo] = &[
            $( DriverMethodInfo {
                name: $name,
                params: stringify!($params),
                result: stringify!($result),
                doc: concat!($($doc, "\n"),*),
            }, )+
        ];

        /// A parsed host-to-driver request. A driver dispatches with an
        /// exhaustive `match`.
        #[derive(Debug, Clone, PartialEq)]
        #[allow(
            clippy::large_enum_variant,
            reason = "a call is parsed once and handled at once; the variants that carry a \
                      project are larger than the rest"
        )]
        pub enum DriverCall {
            $(
                #[doc = concat!("`", $name, "`")]
                $marker($params),
            )+
        }

        impl DriverCall {
            /// Parses a method name and its params.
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
        }

        pub(crate) fn register_driver_schemas(g: &mut schemars::SchemaGenerator) {
            $(
                g.subschema_for::<$params>();
                g.subschema_for::<$result>();
            )+
            g.subschema_for::<DriverEventParams>();
        }
    };
}

driver_methods! {
    /// Handshake; mirrors `Driver::descriptor`. The first call.
    DriverInitialize = "driver/initialize" as DRIVER_INITIALIZE,
        DriverInitializeParams => DriverInitializeResult;
    /// Mirrors `Driver::probe`.
    DriverProbe = "driver/probe" as DRIVER_PROBE, DriverProbeParams => ProbeReport;
    /// Mirrors `Driver::open`: opens or resumes a session.
    SessionOpen = "session/open" as SESSION_OPEN, DriverOpenParams => DriverOpenResult;
    /// Mirrors `DriverSession::start_turn`.
    TurnStart = "turn/start" as TURN_START, DriverTurnInputParams => DriverAck;
    /// Mirrors `DriverSession::steer`. Needs the `steer` capability.
    TurnSteer = "turn/steer" as TURN_STEER, DriverTurnInputParams => DriverAck;
    /// Mirrors `DriverSession::interrupt`.
    TurnInterrupt = "turn/interrupt" as TURN_INTERRUPT, DriverSessionParams => DriverAck;
    /// Mirrors `DriverSession::resolve_request`.
    RequestResolve = "request/resolve" as REQUEST_RESOLVE, DriverResolveParams => DriverAck;
    /// Mirrors `DriverSession::set_config`.
    SessionSetConfig = "session/set_config" as SESSION_SET_CONFIG,
        DriverSetConfigParams => DriverSetConfigResult;
    /// Mirrors `DriverSession::fork`. Needs the `fork` capability.
    SessionFork = "session/fork" as SESSION_FORK, DriverForkParams => DriverForkResult;
    /// Mirrors `DriverSession::rewind`. Needs `rewind` other than `none`.
    SessionRewind = "session/rewind" as SESSION_REWIND, DriverRewindParams => DriverAck;
    /// Mirrors `DriverSession::close`.
    SessionClose = "session/close" as SESSION_CLOSE, DriverSessionParams => DriverAck;
    /// The host asks the driver process to exit cleanly: close every session,
    /// answer, then exit with status 0. The host kills a driver that has not
    /// exited a few seconds after the answer.
    DriverShutdown = "driver/shutdown" as DRIVER_SHUTDOWN, DriverShutdownParams => DriverAck;
}

/// Who the host is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostInfo {
    /// The host program, for example `agentcode`.
    pub name: String,
    /// Its version.
    pub version: String,
}

/// Params of `driver/initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverInitializeParams {
    /// The highest driver protocol version the host speaks.
    pub protocol: u32,
    /// Who the host is.
    pub host: HostInfo,
}

/// Result of `driver/initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverInitializeResult {
    /// The driver protocol version both will speak: the lower of the two.
    pub protocol: u32,
    /// Static facts about the driver.
    pub driver: DriverDescriptor,
}

/// Params of `driver/probe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverProbeParams {
    /// The agent to probe.
    pub agent_id: AgentId,
    /// The agent's driver-specific settings, as in `OpenParams`.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub agent_settings: Map<String, Value>,
    /// The directory to start the agent's program in, when the check
    /// starts one: the project's root for an agent that comes from (or
    /// runs with) a project's own configuration, so a relative command
    /// behaves as it will in a session there. Absent: the driver's own
    /// working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Params of `session/open` (driver protocol).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverOpenParams {
    /// The id the host gives this driver session; every later call and
    /// event for the session uses it.
    pub session_id: String,
    /// What to open.
    #[serde(flatten)]
    pub open: OpenParams,
}

/// Result of `session/open` (driver protocol).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverOpenResult {
    /// The session's capabilities.
    #[serde(deserialize_with = "crate::util::object")]
    pub capabilities: Capabilities,
    /// The configuration in effect.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: SessionConfig,
    /// Reopens the session later. Absent when the driver cannot resume (a
    /// `ready` event may still supply it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_token: Option<ResumeToken>,
}

/// Params naming only a driver session (`turn/interrupt`, `session/close`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverSessionParams {
    /// The driver session.
    pub session_id: String,
}

/// Params of `turn/start` and `turn/steer` (driver protocol). `turn/start`
/// is the only way a turn starts; drivers never start turns by themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverTurnInputParams {
    /// The driver session.
    pub session_id: String,
    /// The input exactly as the client sent it (the server has already
    /// recorded it as a `user_message` item; the driver does not emit one).
    /// The driver lowers `file` blocks (references the agent reads, resolved
    /// against the session's `cwd`), `selection` and `diagnostics` blocks
    /// into whatever its harness takes.
    pub input: Vec<ContentBlock>,
}

/// Params of `request/resolve`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverResolveParams {
    /// The driver session.
    pub session_id: String,
    /// Driver-local request id from `request_opened`.
    pub request_id: String,
    /// The answer. `declined` is a denial for a permission request and "no
    /// answer" for a question; an unknown resolution type is treated as
    /// `declined`.
    pub resolution: Resolution,
}

/// Params of `session/set_config` (driver protocol).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverSetConfigParams {
    /// The driver session.
    pub session_id: String,
    /// The key, as in the client method.
    pub key: String,
    /// The value.
    pub value: ConfigValue,
}

/// Result of `session/set_config` (driver protocol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverSetConfigResult {
    /// When the change takes effect.
    pub effect: ConfigEffect,
}

/// Params of `session/fork` (driver protocol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverForkParams {
    /// The driver session to fork.
    pub session_id: String,
    /// The fork contains this driver-local turn and everything before it.
    /// Absent for the latest turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

/// Result of `session/fork` (driver protocol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverForkResult {
    /// Opens the fork with `session/open` and `resume`.
    pub resume_token: ResumeToken,
}

/// Params of `session/rewind` (driver protocol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverRewindParams {
    /// The driver session.
    pub session_id: String,
    /// Rewind to before this driver-local turn: it and every later turn are
    /// removed from the conversation (and from files, for
    /// `conversation_and_files`).
    pub turn_id: String,
}

/// Params of `driver/shutdown`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverShutdownParams {}

/// An empty successful result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverAck {}

/// Params of the `driver/event` notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverEventParams {
    /// The driver session the event belongs to.
    pub session_id: String,
    /// The event.
    pub event: DriverEvent,
}
