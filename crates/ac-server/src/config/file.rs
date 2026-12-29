//! `config.toml`: loading and checking the user's configuration.
//!
//! One file is read, optionally: `<config dir>/config.toml`. A project's own
//! `.agentcode/config.toml` is never merged into it: the server reads a
//! project's files separately, for that project only and only when it is
//! trusted. They may set agents, MCP servers and permissions only (see
//! [`super::project`]). This crate owns these top-level tables:
//!
//! ```toml
//! [server]
//! name = "workstation"              # shown to clients
//! data_dir = "/srv/agentcode"       # default: $XDG_DATA_HOME/agentcode
//! usage_time_zone = "local"         # local | utc | +02:00
//! telemetry_endpoint = ""           # "" sends nothing; absent: build default
//!
//! [server.limits]                   # every key optional
//! idle_timeout_secs = 300
//!
//! [agents.reviewer]                 # one table per agent id
//! driver = "acp"                    # the driver kind
//! name = "Reviewer"
//! description = "Reviews diffs."
//! model = "..."                     # default session config
//! effort = "high"
//! permission_mode = "plan"
//! mcp = ["github"]                  # names from [mcp]
//! command = ["my-agent", "--acp"]   # any other key: the driver's settings
//!
//! [mcp.github]                      # MCP servers by name
//! type = "stdio"                    # stdio | http | sse
//! command = ["github-mcp"]
//!
//! [usage]
//! keep_after_delete = false
//!
//! [permissions]                     # rules for every native session
//! rules = [{ action = "execute", resource = "git push*", effect = "deny" }]
//!
//! [workflows]                       # see [`super::workflows`]
//! archive_after_push = "commit_and_push"
//!
//! [[workflows.hooks]]
//! on = ["turn.completed"]
//! command = ["/opt/bin/notify"]
//!
//! [nono.projects.prj_example]       # see NONO.md
//! profile = "review"
//! credentials = ["openai"]
//!
//! [projects]                        # see [`super::projects`]
//! dir = "~/code"
//! gh = "gh"
//! fetch = true
//! ```
//!
//! Every other top-level table (`providers`, `listen`, ...) is kept and
//! handed back in [`LoadedConfig::other`] untouched. An unknown key inside
//! `server`, `server.limits`, an `mcp` entry, `usage`, `workflows`, `projects` or
//! `permissions`, and
//! a malformed permission rule, is an error naming the file and the key
//! (see [`super::rules`]). In an agent table, keys other than the ones above
//! are the driver's settings, passed through without interpretation.
//!
//! Directories follow the XDG base directory variables: the config
//! directory is `$XDG_CONFIG_HOME/agentcode` (else `~/.config/agentcode`),
//! the data directory `$XDG_DATA_HOME/agentcode` (else
//! `~/.local/share/agentcode`). Telemetry's own variables (`DO_NOT_TRACK`,
//! `AGENTCODE_TELEMETRY`) are read by `ac-telemetry`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ac_protocol::driver::McpServer;
use ac_protocol::{AgentId, DriverKind};
use serde::Deserialize;
use toml::Table;

use super::agent_file::{self, AgentFile, AgentFileError};
use super::paths::{ConfigPaths, UsageTimeZone};
use super::rules::{PERMISSIONS_TABLE, PermissionRule, parse_rules};
use super::tables::{
    McpServerConfig, OWNED, agent_table, invalid, limits, opt_str, read_file, sub_table,
};
use super::{AgentDefinition, Limits};

/// Why configuration could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A file exists but could not be read.
    #[error("{}: {source}", file.display())]
    Read {
        /// The file.
        file: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// A file is not valid TOML.
    #[error("{}: {message}", file.display())]
    Parse {
        /// The file.
        file: PathBuf,
        /// The parser's message.
        message: String,
    },
    /// A key this crate does not know, inside a table it owns.
    #[error("{}: unknown key `{key}`", file.display())]
    UnknownKey {
        /// The file.
        file: PathBuf,
        /// The key as a dotted path, for example `server.limits.foo`.
        key: String,
    },
    /// A known key with a value that does not fit.
    #[error("{}: `{key}`: {message}", file.display())]
    Invalid {
        /// The file.
        file: PathBuf,
        /// The key as a dotted path.
        key: String,
        /// What is wrong.
        message: String,
    },
    /// No config or data directory could be determined (no `HOME`).
    #[error("cannot find the {0} directory: set HOME or XDG_{0}_HOME")]
    NoDirectory(&'static str),
}

/// The `[server]` table.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSettings {
    /// The server's display name. Absent for the default.
    pub name: Option<String>,
    /// Bounds and timeouts, defaults overridden by `[server.limits]`.
    pub limits: Limits,
    /// The zone days are grouped in.
    pub usage_time_zone: UsageTimeZone,
    /// The telemetry endpoint: absent for the build default, empty for
    /// none.
    pub telemetry_endpoint: Option<String>,
    /// `[usage] keep_after_delete`, when set.
    pub usage_keep_after_delete: Option<bool>,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: None,
            limits: Limits::default(),
            usage_time_zone: UsageTimeZone::Local,
            telemetry_endpoint: None,
            usage_keep_after_delete: None,
        }
    }
}

/// Everything configuration gives the server.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    /// The directories in use (`data_dir` as overridden by
    /// `server.data_dir`).
    pub paths: ConfigPaths,
    /// `[server]`.
    pub server: ServerSettings,
    /// User-selected process isolation for specific projects.
    pub nono: super::nono::Nono,
    /// The user's workflows.
    pub workflows: super::Workflows,
    /// MCP servers by name.
    pub mcp_servers: BTreeMap<String, McpServer>,
    /// Agents from `[agents.*]` tables, in id order.
    pub config_agents: Vec<AgentDefinition>,
    /// The user's agent files.
    pub agent_files: Vec<AgentFile>,
    /// Agent files that could not be loaded; the others were.
    pub problems: Vec<AgentFileError>,
    /// Top-level tables this crate does not own, untouched.
    pub other: Table,
    /// `[permissions] rules`: the user's permission rules, in file order.
    pub permission_rules: Vec<PermissionRule>,
}

/// Loads the user's configuration: `config.toml`, then agent files. A
/// missing file is fine. Synchronous: call it before the async runtime
/// starts, or on a blocking thread.
pub fn load(paths: ConfigPaths) -> Result<LoadedConfig, ConfigError> {
    let user_file = paths.config_file();
    let merged = read_file(&user_file)?.unwrap_or_default();
    from_table(paths, merged)
}

/// Parse a proposed edit before it replaces the on-disk configuration.
pub(crate) fn from_table(paths: ConfigPaths, merged: Table) -> Result<LoadedConfig, ConfigError> {
    let user_file = paths.config_file();
    let from = |_: &str| user_file.clone();

    let empty = Table::new();
    let server = sub_table(&user_file, &merged, "server")?.unwrap_or(&empty);
    let sfile = from("server");
    let mut paths = paths;
    if let Some(d) = opt_str(&sfile, server, "data_dir", "server")? {
        let d = PathBuf::from(d);
        if !d.is_absolute() {
            return Err(invalid(
                &sfile,
                "server.data_dir",
                "must be an absolute path",
            ));
        }
        paths.data_dir = d;
    }
    let usage_time_zone = match opt_str(&sfile, server, "usage_time_zone", "server")? {
        None => UsageTimeZone::Local,
        Some(s) => UsageTimeZone::parse(&s).ok_or_else(|| {
            invalid(
                &sfile,
                "server.usage_time_zone",
                format!("`{s}` is not `local`, `utc` or an offset like `+02:00`"),
            )
        })?,
    };
    let lim = server.get("limits").and_then(toml::Value::as_table);
    let usage = sub_table(&user_file, &merged, "usage")?.unwrap_or(&empty);
    let keep = match usage.get("keep_after_delete") {
        None => None,
        Some(toml::Value::Boolean(b)) => Some(*b),
        Some(_) => {
            return Err(invalid(
                &from("usage"),
                "usage.keep_after_delete",
                "must be true or false",
            ));
        }
    };
    let mut limits = limits(&from("server.limits"), lim)?;
    limits.projects = super::projects::read(&from("projects"), &merged)?;
    let settings = ServerSettings {
        name: opt_str(&sfile, server, "name", "server")?,
        limits,
        usage_time_zone,
        telemetry_endpoint: opt_str(&sfile, server, "telemetry_endpoint", "server")?,
        usage_keep_after_delete: keep,
    };

    let mut mcp_servers = BTreeMap::new();
    if let Some(mcp) = sub_table(&user_file, &merged, "mcp")? {
        for (name, v) in mcp {
            let key = format!("mcp.{name}");
            let file = from(&key);
            let c = McpServerConfig::deserialize(v.clone())
                .map_err(|e| invalid(&file, &key, e.to_string()))?;
            let s = c.to_server(name).map_err(|m| invalid(&file, &key, m))?;
            mcp_servers.insert(name.clone(), s);
        }
    }

    let mut config_agents = Vec::new();
    if let Some(agents) = sub_table(&user_file, &merged, "agents")? {
        for (id, v) in agents {
            let key = format!("agents.{id}");
            let file = from(&key);
            let t = v
                .as_table()
                .ok_or_else(|| invalid(&file, &key, "must be a table"))?;
            config_agents.push(agent_table(&file, id, t, &mcp_servers)?);
        }
    }

    let mut permission_rules = Vec::new();
    if let Some(v) = merged.get(PERMISSIONS_TABLE) {
        let (rules, bad) = parse_rules(v);
        if let Some(p) = bad.into_iter().next() {
            return Err(invalid(&from(PERMISSIONS_TABLE), &p.key, p.message));
        }
        permission_rules = rules;
    }

    let mut agent_files = Vec::new();
    let mut problems = Vec::new();
    let (files, errs) = agent_file::load_dir(&paths.agents_dir(), &mcp_servers);
    agent_files.extend(files);
    problems.extend(errs);

    let nono = super::nono::read(&user_file, &merged)?;
    let workflows = super::workflows::read(&user_file, &merged)?;
    let other: Table = merged
        .into_iter()
        .filter(|(k, _)| !OWNED.contains(&k.as_str()))
        .collect();
    Ok(LoadedConfig {
        paths,
        server: settings,
        nono,
        workflows,
        mcp_servers,
        config_agents,
        agent_files,
        problems,
        other,
        permission_rules,
    })
}

impl LoadedConfig {
    /// Configuration with nothing loaded: defaults only.
    pub fn defaults(paths: ConfigPaths) -> Self {
        Self {
            paths,
            server: ServerSettings::default(),
            nono: super::nono::Nono::default(),
            workflows: super::Workflows::default(),
            mcp_servers: BTreeMap::new(),
            config_agents: Vec::new(),
            agent_files: Vec::new(),
            problems: Vec::new(),
            other: Table::new(),
            permission_rules: Vec::new(),
        }
    }

    /// The agent ids configuration defines (tables and files).
    pub fn agent_ids(&self) -> Vec<AgentId> {
        let mut ids: Vec<AgentId> = self
            .config_agents
            .iter()
            .map(|a| a.id.clone())
            .chain(
                self.agent_files
                    .iter()
                    .map(|f| AgentId::from(f.id.as_str())),
            )
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// The driver kinds configuration names.
    pub fn driver_kinds(&self) -> Vec<DriverKind> {
        let mut kinds: Vec<DriverKind> = self
            .config_agents
            .iter()
            .map(|a| a.driver.clone())
            .chain(
                self.agent_files
                    .iter()
                    .filter_map(|f| f.driver.as_deref().map(DriverKind::from)),
            )
            .collect();
        kinds.sort();
        kinds.dedup();
        kinds
    }
}
