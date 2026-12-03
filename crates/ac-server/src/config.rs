//! What a [`crate::Server`] is built from: its identity, limits and the agents
//! it offers.
//!
//! Loading these from `config.toml` and agent files is a later package (A1);
//! this crate only defines the values.

use std::time::Duration;

use ac_protocol::driver::McpServer;
use ac_protocol::methods::{ServerIdentity, TransportInfo};
use ac_protocol::model::SessionConfig;
use ac_protocol::{AgentId, DriverKind, ServerId};
use serde_json::{Map, Value};
use time::UtcOffset;

/// One selectable agent: a driver plus its settings (agents.md section 1).
///
/// Sessions are routed by agent id, never by driver; two agents may share a
/// driver kind with different settings.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentDefinition {
    /// The id a person picks (`session/create`'s `agent_id`).
    pub id: AgentId,
    /// The driver kind, looked up in the [`ac_driver_api::DriverRegistry`].
    pub driver: DriverKind,
    /// Display name, for example `Claude`.
    pub name: String,
    /// One sentence about the agent. Absent when none.
    pub description: Option<String>,
    /// Driver-specific settings passed to the driver as
    /// `OpenParams::agent_settings`. Never credentials.
    pub settings: Map<String, Value>,
    /// Text for the system prompt (an agent file's body), applied as the
    /// driver's `system_prompt` capability allows.
    pub system_prompt: Option<String>,
    /// Configuration a new session starts from; `session/create`'s `config`
    /// overrides it member by member.
    pub default_config: SessionConfig,
    /// MCP servers passed through to drivers that declare
    /// `mcp_passthrough`.
    pub mcp_servers: Vec<McpServer>,
}

impl AgentDefinition {
    /// An agent with no settings, prompt or default configuration.
    pub fn new(id: impl Into<String>, driver: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: AgentId(id.into()),
            driver: DriverKind(driver.into()),
            name: name.into(),
            description: None,
            settings: Map::new(),
            system_prompt: None,
            default_config: SessionConfig::default(),
            mcp_servers: Vec::new(),
        }
    }

    /// Builder form: sets the driver settings.
    pub fn with_settings(mut self, settings: Map<String, Value>) -> Self {
        self.settings = settings;
        self
    }
}

/// Bounds and timeouts. The defaults suit a real server; tests shrink them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Messages a connection's outbound queue holds before deltas are merged
    /// and, failing that, a session's events are dropped with `sync.lost`.
    pub outbound_queue: usize,
    /// Messages a connection accepts before [`crate::ConnectionTx::send`]
    /// waits.
    pub inbound_queue: usize,
    /// How long a session actor with nothing to do (no turn, no open
    /// request, no subscriber) stays alive before it closes its driver
    /// session and stops. Drivers without `resume` are kept open.
    pub idle_timeout: Duration,
    /// The longest a single driver call may take before the driver session
    /// is treated as broken.
    pub driver_call_timeout: Duration,
    /// Capacity of each driver session's event channel.
    pub driver_event_buffer: usize,
    /// A tool content block (text, diff, terminal output) longer than this
    /// is shortened when stored, keeping head and tail, with `truncated` set.
    pub tool_content_bytes: usize,
    /// Message and reasoning text longer than this is shortened when stored.
    pub item_text_bytes: usize,
    /// Default lifetime of a pairing code.
    pub pairing_ttl: Duration,
    /// Longest lifetime a pairing code may be given.
    pub pairing_ttl_max: Duration,
    /// Failed pairing redemptions a connection may make before it is closed.
    pub pairing_attempts: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            outbound_queue: 1024,
            inbound_queue: 64,
            idle_timeout: Duration::from_secs(300),
            driver_call_timeout: Duration::from_secs(120),
            driver_event_buffer: 256,
            tool_content_bytes: 256 * 1024,
            item_text_bytes: 4 * 1024 * 1024,
            pairing_ttl: Duration::from_secs(300),
            pairing_ttl_max: Duration::from_secs(3600),
            pairing_attempts: 5,
        }
    }
}

/// The server's identity, paths and limits.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    /// Who the server is (`initialize`, `server/info`). The id should be
    /// stable across restarts; the caller persists it.
    pub identity: ServerIdentity,
    /// Absolute path of the data directory, for `server/info`.
    pub data_dir: String,
    /// Absolute path of the configuration directory, for `server/info`.
    pub config_dir: String,
    /// The transports the caller listens on, for `server/info`.
    pub transports: Vec<TransportInfo>,
    /// The offset `usage/summary` uses to group rows by day.
    pub usage_offset: UtcOffset,
    /// Bounds and timeouts.
    pub limits: Limits,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            identity: ServerIdentity {
                id: ServerId::generate(),
                name: "agentcode".to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            },
            data_dir: String::new(),
            config_dir: String::new(),
            transports: Vec::new(),
            usage_offset: UtcOffset::UTC,
            limits: Limits::default(),
        }
    }
}
