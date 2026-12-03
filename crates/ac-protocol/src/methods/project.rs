//! `project/trust` and `project/config`: the "trust this project" step.
//!
//! A project's root may hold its own configuration in `.agentcode/`
//! (`.agentcode/config.toml` and `.agentcode/agents/*.md`). Those files can
//! define agents, the commands the server runs for them and their permission
//! rules, so a project starts untrusted and the server ignores them. A person
//! reviews what they define with `project/config`, then marks the project
//! trusted with `project/trust`; from then on the server loads them.
//! `project/config` answers with a `digest` of what it read, and
//! `project/trust` given that digest trusts only while the files still
//! match it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, DriverKind, ProjectId};
use crate::model::{AgentOrigin, PermissionMode, Project};
use crate::open_enum;

/// Params of `project/trust`. Needs the `admin` scope: trusting lets files in
/// the repository define commands the server will run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectTrustParams {
    /// The project. An unknown project is `not_found`.
    pub project_id: ProjectId,
    /// True to trust the project: its `.agentcode/` files are loaded from
    /// now on. False to withdraw trust: they are ignored again. Setting the
    /// value the project already has succeeds and changes nothing.
    pub trusted: bool,
    /// The `digest` of the `project/config` answer the person reviewed
    /// before trusting. When given with `trusted` true and the project's
    /// files no longer match it, the call changes nothing and fails with
    /// `conflict`, saying the configuration changed since it was
    /// previewed: what is trusted is exactly what was shown. Absent: the
    /// files are trusted as they are when the call arrives (older
    /// clients). Ignored when `trusted` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/trust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectTrustResult {
    /// The project with its new `trusted` flag. When the flag changed, a
    /// `project.changed` event follows on the server feed.
    pub project: Project,
}

/// Params of `project/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigParams {
    /// The project. An unknown project is `not_found`.
    pub project_id: ProjectId,
}

/// Result of `project/config`: what the project's own files define, that is,
/// what trusting it loads. The server reads and parses the files to answer
/// and does nothing else: it runs no command, starts no agent or MCP server
/// and changes no state. The answer describes the files as they are now,
/// whether or not the project is trusted.
///
/// Values of environment variables and HTTP headers are never included,
/// only their names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigResult {
    /// Whether the project is trusted now (its `trusted` flag).
    pub trusted: bool,
    /// The configuration and agent files found under the root's
    /// `.agentcode/` directory, by path. Empty when there are none.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub files: Vec<ProjectConfigFile>,
    /// The agents those files define, by id.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub agents: Vec<ProjectConfigAgent>,
    /// The MCP servers those files define, by name.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub mcp_servers: Vec<ProjectConfigMcpServer>,
    /// Problems that concern the configuration as a whole rather than one
    /// file that cannot be read, for example a table or key a project's file
    /// is not allowed to set (it would be ignored). Empty when there are
    /// none.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub problems: Vec<ProjectConfigProblem>,
    /// The permission rules the configuration file's `[permissions]` table
    /// sets, in file order. Once trusted they apply to every session in
    /// this project on an agent whose driver enforces permission rules. An
    /// `allow` rule widens what an agent may do without asking: show those
    /// prominently. Empty when there are none.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub permission_rules: Vec<ProjectConfigRule>,
    /// A digest of exactly what trusting would load: the files above as
    /// they were read for this answer (every byte, values not shown here
    /// included), which of them are present, and where `.agentcode` and
    /// each file resolve. Pass it to `project/trust` to trust exactly
    /// this. Lower-case hexadecimal; compare it only for equality. Absent
    /// from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// A permission rule a project's configuration file sets
/// (`[permissions] rules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigRule {
    /// The file that sets it, relative to the project root.
    pub file: String,
    /// What the rule is about.
    pub action: PermissionRuleAction,
    /// The glob over the resource (a path, a command line, a URL,
    /// `server:tool` or an agent id).
    pub resource: String,
    /// What it decides.
    pub effect: PermissionRuleEffect,
}

open_enum! {
    /// What a permission rule is about.
    pub enum PermissionRuleAction {
        /// Reading files.
        Read = "read",
        /// Creating or changing files.
        Edit = "edit",
        /// Running commands.
        Execute = "execute",
        /// Fetching URLs.
        Fetch = "fetch",
        /// Calling MCP tools (`server:tool`).
        Mcp = "mcp",
        /// Running a subagent.
        Task = "task",
    }
}

open_enum! {
    /// What a matching permission rule decides.
    pub enum PermissionRuleEffect {
        /// Go ahead without asking: widens what an agent may do.
        Allow = "allow",
        /// Ask the person.
        Ask = "ask",
        /// Refuse.
        Deny = "deny",
    }
}

/// One file under a project's `.agentcode/` directory that trusting would
/// load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigFile {
    /// Path relative to the project root, with `/` separators, for example
    /// `.agentcode/config.toml` or `.agentcode/agents/reviewer.md`.
    pub path: String,
    /// What sort of file it is.
    pub kind: ProjectConfigFileKind,
    /// Why the file cannot be read or parsed. Absent when it parsed; a file
    /// with a problem defines nothing and trusting would not load it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

open_enum! {
    /// What sort of file a project's `.agentcode/` file is.
    pub enum ProjectConfigFileKind {
        /// The configuration file, `.agentcode/config.toml`.
        Config = "config",
        /// An agent file, `.agentcode/agents/<id>.md`.
        Agent = "agent",
    }
}

/// An agent a project's files define, as a person reviews it before
/// trusting the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigAgent {
    /// The agent's id (an agent file's name without `.md`, or the key of an
    /// `[agents.<id>]` table).
    pub id: AgentId,
    /// The file that defines it, relative to the project root, as in
    /// [`ProjectConfigFile::path`]. For an agent defined by both the
    /// configuration file and an agent file, the agent file.
    pub file: String,
    /// The driver kind the definition names. Absent when it names none: the
    /// agent then takes the driver of the agent with the same id that it
    /// replaces (see `replaces`). For display; never branch on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<DriverKind>,
    /// The display name it gives. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its one-sentence description. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The command line the server would run for this agent, program first,
    /// one argument per entry, when the definition names one (for example an
    /// ACP agent's `command`). Absent when it names none and the driver runs
    /// its own program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Names of the environment variables the definition would set for its
    /// command. Values are never included. Empty when none.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub env: Vec<String>,
    /// The default model it sets. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The default permission mode it sets. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<PermissionMode>,
    /// True when it carries `permissions` rules (which allow, ask for or
    /// deny actions). Kept for older clients; `rules` lists them.
    pub permission_rules: bool,
    /// The permission rules it carries (its own `permissions`), in the
    /// order it gives them, in the same shape as the project's
    /// `permission_rules`; `file` is the file that defines the agent. An
    /// `allow` rule lets this agent act without asking: show those
    /// prominently. A rule that cannot be read is left out and named in
    /// `problems`. Empty when it carries none, and from older servers
    /// (which give only `permission_rules`).
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub rules: Vec<ProjectConfigRule>,
    /// True when `rules` is known not to be all of its own rules: an entry
    /// could not be read, or its `permissions` is not a list. What was left
    /// out is named in `problems`. A client must then not say that every
    /// rule is listed, and should send the person to the agent's file.
    /// Absent (false) from older servers, which do not say.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub rules_incomplete: bool,
    /// Names of the MCP servers it would be given, from the project's or the
    /// user's configuration. Empty when none.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub mcp: Vec<String>,
    /// When an agent with this id already exists outside the project, where
    /// that agent comes from: trusting the project replaces it with this
    /// definition whenever this project is given. Absent for a new id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<AgentOrigin>,
}

/// An MCP server a project's configuration file defines (`[mcp.<name>]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigMcpServer {
    /// The server's name.
    pub name: String,
    /// The file that defines it, relative to the project root.
    pub file: String,
    /// How it is reached.
    pub transport: McpTransport,
    /// For `stdio`: the command line the server would run, program first,
    /// one argument per entry. Absent for other transports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// For `stdio`: the working directory it would run in. Absent for the
    /// session's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// For `http` and `sse`: the URL the server would connect to. Absent for
    /// `stdio`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// For `stdio`: names of the environment variables it would be given.
    /// Values are never included. Empty when none.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub env: Vec<String>,
    /// For `http` and `sse`: names of the headers it would send. Values are
    /// never included. Empty when none.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub headers: Vec<String>,
    /// True when the user's configuration already defines an MCP server with
    /// this name, which trusting the project would change.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub replaces: bool,
}

open_enum! {
    /// How an MCP server is reached.
    pub enum McpTransport {
        /// A child process speaking MCP on stdio.
        Stdio = "stdio",
        /// Streamable HTTP.
        Http = "http",
        /// The older HTTP with server-sent events transport.
        Sse = "sse",
    }
}

/// A problem with a project's configuration as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigProblem {
    /// What is wrong, as a sentence for a person.
    pub message: String,
    /// The file it concerns, relative to the project root. Absent when it
    /// concerns no single file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The configuration key it concerns, dotted, for example `server` or
    /// `agents.reviewer.command`. Absent when it concerns no single key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}
