//! Agents, projects, tokens, scopes and client identity.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::driver::ProbeReport;
use crate::ids::{AgentId, DriverKind, MachineId, ProjectId, TokenId};
use crate::model::capabilities::{Capabilities, ConfigOption};
use crate::open_enum;
use crate::timestamp::Timestamp;

open_enum! {
    /// A permission a token carries. Scopes are not hierarchical: a token's
    /// list names everything it may do (pairing and `auth/token/create`
    /// normally grant `read` together with `operate`).
    ///
    /// An unknown scope grants nothing: a server that meets one in a token
    /// ignores it, and a client must not assume it allows anything.
    pub enum Scope {
        /// List, get, subscribe, diffs, usage.
        Read = "read",
        /// Create sessions, start and interrupt turns, answer requests,
        /// revert.
        Operate = "operate",
        /// Tokens, pairing, the telemetry setting, agent and server
        /// configuration.
        Admin = "admin",
    }
}

/// What a method requires of the connection (the method table's `scope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequiredScope {
    /// Nothing: callable without a token (`initialize`, `auth/pair/redeem`).
    None,
    /// An initialized connection with any scope.
    Any,
    /// The `read` scope.
    Read,
    /// The `operate` scope.
    Operate,
    /// The `admin` scope.
    Admin,
}

impl RequiredScope {
    /// The scope a token must hold, if any.
    pub fn scope(self) -> Option<Scope> {
        match self {
            Self::None | Self::Any => None,
            Self::Read => Some(Scope::Read),
            Self::Operate => Some(Scope::Operate),
            Self::Admin => Some(Scope::Admin),
        }
    }

    /// Whether a connection holding `granted` may call the method. Exact
    /// membership: scopes do not imply one another, and an unknown scope
    /// grants nothing.
    pub fn is_satisfied_by(self, granted: &[Scope]) -> bool {
        self.scope().is_none_or(|s| granted.contains(&s))
    }
}

open_enum! {
    /// What sort of client is connecting.
    pub enum ClientKind {
        /// An editor plugin, for example Neovim.
        Editor = "editor",
        /// The web UI in a browser.
        Web = "web",
        /// The desktop app.
        Desktop = "desktop",
        /// The command-line interface.
        Cli = "cli",
        /// Anything else.
        Other = "other",
    }
}

/// Who a client is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClientInfo {
    /// The client's name, for example `agentcode.nvim`. Shown in
    /// `resolved_by`.
    pub name: String,
    /// The client's version.
    pub version: String,
    /// What sort of client it is.
    pub kind: ClientKind,
}

/// A root directory on the server's machine, usually a git repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    /// The project's id.
    pub id: ProjectId,
    /// Absolute path of the root directory.
    pub root: String,
    /// Display name; defaults to the root's last path component.
    pub name: String,
    /// True when the root is a git repository, so checkpoints and worktrees
    /// are available.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub git: bool,
    /// When it was added.
    pub created_at: Timestamp,
    /// True when a person has marked this project trusted (`project/trust`),
    /// so the server loads its own configuration and agent files (the
    /// root's `.agentcode/` directory). Absent means not trusted: those files
    /// are ignored. A project always starts untrusted, including one removed
    /// and added again.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub trusted: bool,
    /// True when the root has a `.agentcode/` directory holding a
    /// configuration file or agent files, so there is something that
    /// trusting the project would load (`project/config` shows what).
    /// Computed by the server when it answers, never stored. Absent means
    /// none was found or the server did not look.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub local_config: bool,
    /// True when a person archived the project (`project/update`): it is
    /// left out of what a person browses, with its sessions; nothing is
    /// deleted. Clients filter; `project/list` returns archived projects
    /// too. Adding its directory again (`project/add`) or creating a
    /// session in it unarchives it. Absent means not archived.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub archived: bool,
    /// The project's place among the projects, lowest first
    /// (`project/reorder`). Projects without one come after those with one,
    /// by name. Absent until the projects are arranged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// The project's `origin` remote, when its root is a git repository
    /// that has one. Computed by the server when it answers, never stored.
    /// Projects on different machines with the same `remote.key` are
    /// checkouts of one repository; clients show them as one project.
    /// Absent when there is none, and from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<ProjectRemote>,
    /// The machine the project's root is on, when it is not this server's
    /// own: a relaying server sets it on the projects of the machines it
    /// relays (`machine/list`). `root` is then a path on that machine.
    /// Absent for a project on this server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
}

/// A project's `origin` remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRemote {
    /// The remote's URL with any credentials removed: a user name and
    /// password in an `http` or `https` URL are dropped, and a password in
    /// any other. It is what another machine clones (`project/create`).
    pub url: String,
    /// What identifies the repository, the same for every URL form that
    /// names it: the host in lower case (with a port that is not the
    /// scheme's default), `/`, and the path without a leading `/`, a
    /// trailing `/` or a final `.git`. `git@github.com:me/app.git`,
    /// `ssh://git@github.com/me/app` and `https://github.com/me/app.git`
    /// all give `github.com/me/app`. A remote that is a directory gives its
    /// absolute path, without a final `.git`. Compare only for equality.
    pub key: String,
}

/// An agent as `agent/list` describes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentInfo {
    /// The agent's id; pass it as `agent_id` to `session/create`.
    pub id: AgentId,
    /// The driver kind behind it. For display; never branch on it.
    pub driver: DriverKind,
    /// The display name, for example `Claude`.
    pub name: String,
    /// One sentence about the agent (an agent file's `description`). Absent
    /// when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether it can be used now.
    pub availability: Availability,
    /// The latest probe result. Absent before the first probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<ProbeReport>,
    /// When the latest probe ran. Absent before the first probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probed_at: Option<Timestamp>,
    /// The models it offers, as the latest probe saw them before any session
    /// exists. Empty when unknown. Once a session is open, its
    /// `capabilities.config` is authoritative for what can be set.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub models: Vec<ModelInfo>,
    /// Its configuration options (model, effort, driver-defined).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: Vec<ConfigOption>,
    /// Its capabilities as far as known before a session opens; a session's
    /// own `capabilities` are authoritative.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub capabilities: Capabilities,
    /// For an agent file with `permissions` rules: whether this driver
    /// enforces them (`true` only on drivers that evaluate rules, such as the
    /// native loop). Absent when the agent defines no rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_rules_enforced: Option<bool>,
    /// Where the agent's definition comes from. Absent when the server does
    /// not say (treat it as unknown, not as built in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<AgentOrigin>,
}

open_enum! {
    /// Where an agent's definition comes from, so a client can show it.
    pub enum AgentOrigin {
        /// One of the server's built-in agents, with no configuration.
        BuiltIn = "built_in",
        /// The user's own configuration: `config.toml` or an agent file in
        /// the user's configuration directory.
        User = "user",
        /// A trusted project's own configuration: its `.agentcode/config.toml`
        /// or `.agentcode/agents/*.md`. Only listed when `agent/list` or
        /// `agent/probe` is given that project.
        Project = "project",
    }
}

open_enum! {
    /// Whether an agent can be used now.
    pub enum Availability {
        /// Installed and authenticated.
        Available = "available",
        /// The harness is not installed; `probe.message` says how to fix it.
        NotInstalled = "not_installed",
        /// Installed but not signed in; `probe.message` says how to fix it.
        Unauthenticated = "unauthenticated",
        /// The probe failed; `probe.message` has the detail.
        Error = "error",
        /// Not probed yet.
        NotProbed = "unknown",
    }
}

/// A model an agent offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelInfo {
    /// The id to use as `config.model`, for example `claude-opus-5-5` or
    /// `anthropic/claude-opus-5-5`.
    pub id: String,
    /// Display name. Absent to show `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// True for the driver's default model.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub default: bool,
    /// Reasoning efforts this model accepts as `config.effort`. Empty when it
    /// has no effort setting.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub efforts: Vec<String>,
    /// Context window in tokens. Absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
}

/// An access token's metadata. Never includes the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TokenInfo {
    /// The token's id.
    pub id: TokenId,
    /// A name chosen when it was created, for example `laptop`.
    pub name: String,
    /// What it may do.
    pub scopes: Vec<Scope>,
    /// When it was created.
    pub created_at: Timestamp,
    /// When it was last used. Absent if never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<Timestamp>,
    /// When it stops working. Absent if it does not expire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
}
