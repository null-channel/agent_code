//! What a [`crate::Server`] is built from: its identity, limits and the agents
//! it offers, and loading them from configuration.
//!
//! - [`file`]: `config.toml` from the user's config directory ([`load`]).
//! - [`paths`]: the config and data directories.
//! - [`agent_file`]: agent files (Markdown with front matter).
//! - [`agents`]: the server's agent list: built-in defaults, config tables,
//!   then files, by precedence.
//! - [`project`] and [`project_agents`]: a project's own `.agentcode/`
//!   files, read from inside its root only, and the agents they define.
//!   The server loads them only for a trusted project. [`digest`] tells
//!   whether they changed.
//! - [`rules`]: the `[permissions]` table (user and project permission
//!   rules).
//! - [`command`]: whether an agent's command line depends on the directory
//!   it starts in.

pub mod agent_file;
pub mod agents;
pub mod command;
pub(crate) mod deployment;
pub mod digest;
pub mod file;
pub mod nono;
pub mod paths;
pub mod project;
pub mod project_agents;
pub mod projects;
pub mod rules;
mod tables;
pub mod workflows;

pub use agent_file::{AgentFile, AgentFileError};
pub use agents::{AgentSources, DefaultAgent, default_agents, resolve_agents};
pub use command::relative_command;
pub use digest::{
    ConfigDigest, digest_from_hex, digest_hex, project_config_digest, project_config_stamp,
};
pub use file::{ConfigError, LoadedConfig, ServerSettings, load};
pub use paths::{ConfigPaths, UsageTimeZone};
pub use project::{ProjectConfig, ProjectFileLimits, has_project_config, read_project};
pub use project_agents::{ProjectAgent, resolve_project_agents};
pub use projects::ProjectsSettings;
pub use rules::PermissionRule;
pub use tables::McpServerConfig;
pub use workflows::{ArchiveAfterPush, Workflows};

use std::time::Duration;

use ac_protocol::driver::McpServer;
use ac_protocol::methods::{ServerIdentity, TransportInfo};
use ac_protocol::model::{AgentOrigin, SessionConfig};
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
    /// For an agent with permission rules (in `settings`): whether its
    /// driver enforces them, as `agent/list` reports. Absent when it has
    /// none.
    pub permission_rules_enforced: Option<bool>,
    /// Where the definition comes from, as `agent/list` reports it.
    /// [`AgentDefinition::new`] makes a built-in one; [`resolve_agents`]
    /// marks those from configuration as the user's.
    pub origin: AgentOrigin,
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
            permission_rules_enforced: None,
            origin: AgentOrigin::BuiltIn,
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
    /// Failed pairing redemptions one source (an IP address, an IPv6 /64)
    /// may make within [`Limits::pairing_window`]; its further attempts are
    /// refused, without looking at the code, until the window has moved
    /// on. Trusted local peers are one source of their own.
    pub pairing_attempts_source: u32,
    /// Failed pairing redemptions across all sources within
    /// [`Limits::pairing_window`]. Past it, only a source with no failure
    /// in the window may try (once), so one peer's failures cannot stop
    /// pairing for everyone while brute force stays bounded: at most this
    /// many guesses plus one per distinct source per window.
    pub pairing_attempts_global: u32,
    /// The window the pairing limits count in.
    pub pairing_window: Duration,
    /// How long a peer that must authenticate (not trusted local) has to
    /// complete `initialize` after connecting; it is closed otherwise.
    pub initialize_timeout: Duration,
    /// The longest an agent probe may take; a slower one reports the agent
    /// as not installed, saying it timed out.
    pub probe_timeout: Duration,
    /// Commands a session actor holds before callers get `conflict` (busy).
    pub actor_queue: usize,
    /// Item events held for the next turn (a driver emitting items with no
    /// turn to attach them to) before more are dropped.
    pub held_events: usize,
    /// A request's stored body (title, descriptions, question text) is
    /// shortened to about this many bytes.
    pub request_bytes: usize,
    /// A turn's stored error text is shortened to this many bytes.
    pub error_bytes: usize,
    /// `fs/read` content and `workspace/diff` results are bounded to this
    /// many bytes; what is cut is marked `truncated` (diffs are cut file by
    /// file).
    pub result_bytes: usize,
    /// How often store maintenance runs: archiving inactive sessions after
    /// two weeks, pruning old events, idempotency
    /// records, expired tokens and pairing codes, and closing connections
    /// whose token expired or was revoked.
    pub maintenance_interval: Duration,
    /// Events older than this may be pruned (the tables keep the result).
    pub event_retention: Duration,
    /// The newest events of every session kept whatever their age.
    pub event_keep_latest: u64,
    /// How long idempotency records are kept (at least 24 hours).
    pub idempotency_retention: Duration,
    /// Agent files read from one project's `.agentcode/agents/`; more are
    /// reported and ignored.
    pub project_agent_files: usize,
    /// The largest file read from a project's `.agentcode/`, in bytes.
    pub project_file_bytes: usize,
    /// Directory entries one `project/browse` call examines at most; past
    /// it the listing stops and says `truncated`.
    pub browse_entries: usize,
    /// The longest one `project/browse` call takes, waiting for its turn
    /// included; a slower listing (a hung network mount) answers with no
    /// entries and `truncated`.
    pub browse_timeout: Duration,
    /// `project/browse` listings that read the disk at once. A listing that
    /// outlives its time limit keeps its place until the read returns, so
    /// hung reads cannot pile up threads.
    pub browse_concurrent: usize,
    /// The `[projects]` table: where new projects go, the `gh` program,
    /// and whether to fetch before a session. Carried with the limits so
    /// it reaches the server with them.
    pub projects: ProjectsSettings,
    /// The longest a `git clone` for `project/create` may take before it
    /// is stopped.
    pub git_clone_timeout: Duration,
    /// The longest the fetch before a session may take; the session starts
    /// either way.
    pub git_fetch_timeout: Duration,
    /// The longest a commit, a `git push` or a `gh` command may take.
    pub git_push_timeout: Duration,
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
            pairing_attempts_source: 10,
            pairing_attempts_global: 20,
            pairing_window: Duration::from_secs(60),
            initialize_timeout: Duration::from_secs(10),
            probe_timeout: Duration::from_secs(30),
            actor_queue: 256,
            held_events: 1024,
            request_bytes: 64 * 1024,
            error_bytes: 16 * 1024,
            result_bytes: 8 * 1024 * 1024,
            maintenance_interval: Duration::from_secs(600),
            event_retention: Duration::from_secs(30 * 24 * 3600),
            event_keep_latest: 2000,
            idempotency_retention: Duration::from_secs(24 * 3600),
            project_agent_files: 64,
            project_file_bytes: 128 * 1024,
            browse_entries: 10_000,
            browse_timeout: Duration::from_secs(2),
            browse_concurrent: 4,
            projects: ProjectsSettings::default(),
            git_clone_timeout: Duration::from_secs(15 * 60),
            git_fetch_timeout: Duration::from_secs(10),
            git_push_timeout: Duration::from_secs(120),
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
    /// The home directory of the server's user, which a path beginning
    /// with `~` means (`project/add`, `project/browse`). `None` when it is
    /// not known: such a path is then `invalid_params`.
    pub home_dir: Option<String>,
    /// The transports the caller listens on, for `server/info`.
    pub transports: Vec<TransportInfo>,
    /// The offset `usage/summary` uses to group rows by day.
    pub usage_offset: UtcOffset,
    /// The user's event hooks and archive rule.
    pub workflows: Workflows,
    /// Expose user configuration editors. Only enable when config_dir is the
    /// user's real configuration directory and workflows came from it.
    pub workflow_editor: bool,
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
                built_at: None,
            },
            data_dir: String::new(),
            config_dir: String::new(),
            home_dir: None,
            transports: Vec::new(),
            usage_offset: UtcOffset::UTC,
            workflows: Workflows::default(),
            workflow_editor: false,
            limits: Limits::default(),
        }
    }
}
