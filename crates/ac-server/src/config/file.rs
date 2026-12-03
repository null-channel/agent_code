//! `config.toml`: loading, merging and checking.
//!
//! Two files are read, both optional: `<config dir>/config.toml` and, when
//! a project is given, `<project>/.agentcode/config.toml`. The project's
//! values win, table by table and key by key. This crate owns four
//! top-level tables:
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
//! ```
//!
//! Every other top-level table (`providers`, `listen`, ...) is kept and
//! handed back in [`LoadedConfig::other`] untouched. An unknown key inside
//! `server`, `server.limits`, an `mcp` entry or `usage` is an error naming
//! the file and the key. In an agent table, keys other than the ones above
//! are the driver's settings, passed through without interpretation.
//!
//! Directories follow the XDG base directory variables: the config
//! directory is `$XDG_CONFIG_HOME/agentcode` (else `~/.config/agentcode`),
//! the data directory `$XDG_DATA_HOME/agentcode` (else
//! `~/.local/share/agentcode`). Telemetry's own variables (`DO_NOT_TRACK`,
//! `AGENTCODE_TELEMETRY`) are read by `ac-telemetry`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ac_protocol::driver::{McpHttpServer, McpServer, McpSseServer, McpStdioServer};
use ac_protocol::model::{PermissionMode, SessionConfig};
use ac_protocol::{AgentId, DriverKind};
use serde::Deserialize;
use serde_json::{Map, Value};
use time::UtcOffset;
use toml::Table;

use super::agent_file::{self, AgentFile, AgentFileError};
use super::{AgentDefinition, Limits};

/// The file name in the config directory and in `.agentcode/`.
pub const CONFIG_FILE: &str = "config.toml";
/// The project directory holding `config.toml` and `agents/`.
pub const PROJECT_DIR: &str = ".agentcode";
/// The agents directory under the config directory or `.agentcode/`.
pub const AGENTS_DIR: &str = "agents";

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

/// Where configuration and data live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    /// The config directory (`config.toml`, `agents/`).
    pub config_dir: PathBuf,
    /// The data directory (database, worktrees).
    pub data_dir: PathBuf,
}

impl ConfigPaths {
    /// From the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// From an environment lookup (for tests).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let var = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME");
        let base = |xdg: &str, rel: &str, what: &'static str| {
            var(xdg)
                .filter(|p| p.is_absolute())
                .or_else(|| home.as_ref().map(|h| h.join(rel)))
                .map(|p| p.join("agentcode"))
                .ok_or(ConfigError::NoDirectory(what))
        };
        Ok(Self {
            config_dir: base("XDG_CONFIG_HOME", ".config", "CONFIG")?,
            data_dir: base("XDG_DATA_HOME", ".local/share", "DATA")?,
        })
    }

    /// `<config dir>/config.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE)
    }

    /// `<config dir>/agents`.
    pub fn agents_dir(&self) -> PathBuf {
        self.config_dir.join(AGENTS_DIR)
    }
}

/// How `usage/summary` decides what day a row falls on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageTimeZone {
    /// The machine's offset, read when the server starts.
    #[default]
    Local,
    /// A fixed offset (`utc` is zero).
    Fixed(UtcOffset),
}

impl UsageTimeZone {
    fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("local") {
            return Some(Self::Local);
        }
        if s.eq_ignore_ascii_case("utc") || s == "Z" {
            return Some(Self::Fixed(UtcOffset::UTC));
        }
        let (sign, rest) = match s.as_bytes().first()? {
            b'+' => (1i8, &s[1..]),
            b'-' => (-1i8, &s[1..]),
            _ => return None,
        };
        let (h, m) = rest.split_once(':').unwrap_or((rest, "0"));
        let h: i8 = h.parse().ok()?;
        let m: i8 = m.parse().ok()?;
        UtcOffset::from_hms(sign * h, sign * m, 0)
            .ok()
            .map(Self::Fixed)
    }

    /// The zone to group days in. Call before the async runtime starts:
    /// reading the local offset needs a single-threaded process.
    pub fn resolve(self) -> ac_usage::LocalZone {
        match self {
            Self::Local => ac_usage::LocalZone::detect(),
            Self::Fixed(o) => ac_usage::LocalZone::Fixed(o),
        }
    }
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

/// An MCP server as configured (`[mcp.<name>]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerConfig {
    /// `stdio` (default when `command` is set), `http` or `sse`.
    #[serde(rename = "type", default)]
    pub transport: Option<String>,
    /// For `stdio`: the program and its arguments.
    #[serde(default)]
    pub command: Vec<String>,
    /// For `stdio`: extra environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// For `stdio`: the working directory.
    #[serde(default)]
    pub cwd: Option<String>,
    /// For `http` and `sse`: the URL.
    #[serde(default)]
    pub url: Option<String>,
    /// For `http` and `sse`: extra headers.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

impl McpServerConfig {
    fn to_server(&self, name: &str) -> Result<McpServer, String> {
        let transport = match &self.transport {
            Some(t) => t.as_str(),
            None if !self.command.is_empty() => "stdio",
            None => return Err("`type` is required (stdio, http or sse)".to_owned()),
        };
        let url = || {
            self.url
                .clone()
                .ok_or_else(|| format!("`url` is required for `{transport}`"))
        };
        match transport {
            "stdio" => {
                if self.command.is_empty() {
                    return Err("`command` is required for `stdio`".to_owned());
                }
                Ok(McpServer::Stdio(McpStdioServer {
                    name: name.to_owned(),
                    command: self.command.clone(),
                    env: self.env.clone(),
                    cwd: self.cwd.clone(),
                }))
            }
            "http" => Ok(McpServer::Http(McpHttpServer {
                name: name.to_owned(),
                url: url()?,
                headers: self.headers.clone(),
            })),
            "sse" => Ok(McpServer::Sse(McpSseServer {
                name: name.to_owned(),
                url: url()?,
                headers: self.headers.clone(),
            })),
            other => Err(format!(
                "unknown MCP transport `{other}` (stdio, http or sse)"
            )),
        }
    }
}

/// Everything configuration gives the server.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    /// The directories in use (`data_dir` as overridden by
    /// `server.data_dir`).
    pub paths: ConfigPaths,
    /// The project whose `.agentcode/` was read, if any.
    pub project: Option<PathBuf>,
    /// `[server]`.
    pub server: ServerSettings,
    /// MCP servers by name.
    pub mcp_servers: BTreeMap<String, McpServer>,
    /// Agents from `[agents.*]` tables, in id order.
    pub config_agents: Vec<AgentDefinition>,
    /// Agent files: the user's, then the project's (a later one wins).
    pub agent_files: Vec<AgentFile>,
    /// Agent files that could not be loaded; the others were.
    pub problems: Vec<AgentFileError>,
    /// Top-level tables this crate does not own, untouched.
    pub other: Table,
}

const OWNED: &[&str] = &["server", "agents", "mcp", "usage"];
const SERVER_KEYS: &[&str] = &[
    "name",
    "data_dir",
    "usage_time_zone",
    "telemetry_endpoint",
    "limits",
];
const USAGE_KEYS: &[&str] = &["keep_after_delete"];
const AGENT_KEYS: &[&str] = &[
    "driver",
    "name",
    "description",
    "model",
    "effort",
    "permission_mode",
    "mcp",
];

/// Limits a config may set, with their units.
const LIMIT_KEYS: &[&str] = &[
    "idle_timeout_secs",
    "driver_call_timeout_secs",
    "probe_timeout_secs",
    "maintenance_interval_secs",
    "event_retention_days",
    "event_keep_latest",
    "outbound_queue",
    "inbound_queue",
    "driver_event_buffer",
    "actor_queue",
    "tool_content_bytes",
    "item_text_bytes",
    "result_bytes",
    "pairing_attempts",
];

fn read_file(path: &Path) -> Result<Option<Table>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(ConfigError::Read {
                file: path.to_owned(),
                source,
            });
        }
    };
    let table: Table = toml::from_str(&text).map_err(|e| ConfigError::Parse {
        file: path.to_owned(),
        message: e.to_string(),
    })?;
    check_keys(path, &table)?;
    Ok(Some(table))
}

fn unknown(file: &Path, key: String) -> ConfigError {
    ConfigError::UnknownKey {
        file: file.to_owned(),
        key,
    }
}

fn invalid(file: &Path, key: &str, message: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        file: file.to_owned(),
        key: key.to_owned(),
        message: message.into(),
    }
}

fn sub_table<'t>(file: &Path, t: &'t Table, key: &str) -> Result<Option<&'t Table>, ConfigError> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::Table(x)) => Ok(Some(x)),
        Some(_) => Err(invalid(file, key, "must be a table")),
    }
}

/// Checks one file's owned tables for unknown keys.
fn check_keys(file: &Path, t: &Table) -> Result<(), ConfigError> {
    if let Some(server) = sub_table(file, t, "server")? {
        for k in server.keys() {
            if !SERVER_KEYS.contains(&k.as_str()) {
                return Err(unknown(file, format!("server.{k}")));
            }
        }
        if let Some(limits) = sub_table(file, server, "limits")
            .map_err(|_| invalid(file, "server.limits", "must be a table"))?
        {
            for k in limits.keys() {
                if !LIMIT_KEYS.contains(&k.as_str()) {
                    return Err(unknown(file, format!("server.limits.{k}")));
                }
            }
        }
    }
    if let Some(usage) = sub_table(file, t, "usage")? {
        for k in usage.keys() {
            if !USAGE_KEYS.contains(&k.as_str()) {
                return Err(unknown(file, format!("usage.{k}")));
            }
        }
    }
    for table in ["agents", "mcp"] {
        if let Some(x) = sub_table(file, t, table)? {
            for (name, v) in x {
                if !v.is_table() {
                    return Err(invalid(file, &format!("{table}.{name}"), "must be a table"));
                }
            }
        }
    }
    if let Some(mcp) = sub_table(file, t, "mcp")? {
        for (name, v) in mcp {
            if let Err(e) = McpServerConfig::deserialize(v.clone()) {
                let msg = e.to_string();
                let key = msg
                    .split('`')
                    .nth(1)
                    .filter(|_| msg.contains("unknown field"))
                    .map(|k| format!("mcp.{name}.{k}"));
                return Err(match key {
                    Some(key) => unknown(file, key),
                    None => invalid(file, &format!("mcp.{name}"), msg),
                });
            }
        }
    }
    Ok(())
}

/// Merges `over` into `base`: tables recursively, anything else replaced.
fn merge(base: &mut Table, over: Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

fn to_json(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.iter().map(to_json).collect()),
        toml::Value::Table(t) => Value::Object(t.iter().map(|(k, v)| (k.clone(), to_json(v))).collect()),
    }
}

fn opt_str(file: &Path, t: &Table, key: &str, path: &str) -> Result<Option<String>, ConfigError> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(invalid(file, &format!("{path}.{key}"), "must be a string")),
    }
}

fn limits(file: &Path, t: Option<&Table>) -> Result<Limits, ConfigError> {
    let mut l = Limits::default();
    let Some(t) = t else { return Ok(l) };
    for (k, v) in t {
        let key = format!("server.limits.{k}");
        let n = v
            .as_integer()
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid(file, &key, "must be a positive integer"))?;
        let size = usize::try_from(n).unwrap_or(usize::MAX);
        let secs = Duration::from_secs(n);
        match k.as_str() {
            "idle_timeout_secs" => l.idle_timeout = secs,
            "driver_call_timeout_secs" => l.driver_call_timeout = secs,
            "probe_timeout_secs" => l.probe_timeout = secs,
            "maintenance_interval_secs" => l.maintenance_interval = secs,
            "event_retention_days" => {
                l.event_retention = Duration::from_secs(n.saturating_mul(24 * 3600));
            }
            "event_keep_latest" => l.event_keep_latest = n,
            "outbound_queue" => l.outbound_queue = size,
            "inbound_queue" => l.inbound_queue = size,
            "driver_event_buffer" => l.driver_event_buffer = size,
            "actor_queue" => l.actor_queue = size,
            "tool_content_bytes" => l.tool_content_bytes = size,
            "item_text_bytes" => l.item_text_bytes = size,
            "result_bytes" => l.result_bytes = size,
            "pairing_attempts" => l.pairing_attempts = u32::try_from(n).unwrap_or(u32::MAX),
            _ => return Err(unknown(file, key)),
        }
    }
    Ok(l)
}

/// Reads one `[agents.<id>]` table.
fn agent_table(
    file: &Path,
    id: &str,
    t: &Table,
    mcp: &BTreeMap<String, McpServer>,
) -> Result<AgentDefinition, ConfigError> {
    let path = format!("agents.{id}");
    let driver = opt_str(file, t, "driver", &path)?
        .ok_or_else(|| invalid(file, &format!("{path}.driver"), "is required"))?;
    let mut def = AgentDefinition::new(id, driver, id);
    if let Some(name) = opt_str(file, t, "name", &path)? {
        def.name = name;
    }
    def.description = opt_str(file, t, "description", &path)?;
    def.default_config = SessionConfig {
        model: opt_str(file, t, "model", &path)?,
        effort: opt_str(file, t, "effort", &path)?,
        permission_mode: opt_str(file, t, "permission_mode", &path)?
            .map(|m| PermissionMode::from(m.as_str())),
        ..SessionConfig::default()
    };
    if let Some(v) = t.get("mcp") {
        let names: Vec<String> = v
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect::<Vec<_>>())
            .filter(|n| n.len() == v.as_array().map_or(0, Vec::len))
            .ok_or_else(|| invalid(file, &format!("{path}.mcp"), "must be a list of names"))?;
        def.mcp_servers = resolve_mcp(&names, mcp)
            .map_err(|m| invalid(file, &format!("{path}.mcp"), m))?;
    }
    let settings: Map<String, Value> = t
        .iter()
        .filter(|(k, _)| !AGENT_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), to_json(v)))
        .collect();
    def.settings = settings;
    Ok(def)
}

/// The MCP servers named, in order. An unknown name is an error.
pub(crate) fn resolve_mcp(
    names: &[String],
    mcp: &BTreeMap<String, McpServer>,
) -> Result<Vec<McpServer>, String> {
    names
        .iter()
        .map(|n| {
            mcp.get(n)
                .cloned()
                .ok_or_else(|| format!("no MCP server named `{n}` in [mcp]"))
        })
        .collect()
}

/// Loads configuration: the user's `config.toml`, then the project's on
/// top, then agent files. Missing files are fine. Synchronous: call it
/// before the async runtime starts, or on a blocking thread.
pub fn load(paths: ConfigPaths, project: Option<&Path>) -> Result<LoadedConfig, ConfigError> {
    let user_file = paths.config_file();
    let project_file = project.map(|p| p.join(PROJECT_DIR).join(CONFIG_FILE));
    let mut merged = Table::new();
    // Which file last defined each owned key, for error messages.
    let mut origin: BTreeMap<String, PathBuf> = BTreeMap::new();
    for file in std::iter::once(&user_file).chain(project_file.as_ref()) {
        let Some(t) = read_file(file)? else { continue };
        for (table, v) in &t {
            if let toml::Value::Table(inner) = v {
                for k in inner.keys() {
                    origin.insert(format!("{table}.{k}"), file.clone());
                }
            }
            origin.insert(table.clone(), file.clone());
        }
        merge(&mut merged, t);
    }
    let from = |key: &str| origin.get(key).cloned().unwrap_or_else(|| user_file.clone());

    let empty = Table::new();
    let server = sub_table(&user_file, &merged, "server")?.unwrap_or(&empty);
    let sfile = from("server");
    let mut paths = paths;
    if let Some(d) = opt_str(&sfile, server, "data_dir", "server")? {
        let d = PathBuf::from(d);
        if !d.is_absolute() {
            return Err(invalid(&sfile, "server.data_dir", "must be an absolute path"));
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
            return Err(invalid(&from("usage"), "usage.keep_after_delete", "must be true or false"));
        }
    };
    let settings = ServerSettings {
        name: opt_str(&sfile, server, "name", "server")?,
        limits: limits(&from("server.limits"), lim)?,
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
            let t = v.as_table().ok_or_else(|| invalid(&file, &key, "must be a table"))?;
            config_agents.push(agent_table(&file, id, t, &mcp_servers)?);
        }
    }

    let mut agent_files = Vec::new();
    let mut problems = Vec::new();
    let dirs = std::iter::once(paths.agents_dir())
        .chain(project.map(|p| p.join(PROJECT_DIR).join(AGENTS_DIR)));
    for dir in dirs {
        let (files, errs) = agent_file::load_dir(&dir, &mcp_servers);
        agent_files.extend(files);
        problems.extend(errs);
    }

    let other: Table = merged
        .into_iter()
        .filter(|(k, _)| !OWNED.contains(&k.as_str()))
        .collect();
    Ok(LoadedConfig {
        paths,
        project: project.map(Path::to_path_buf),
        server: settings,
        mcp_servers,
        config_agents,
        agent_files,
        problems,
        other,
    })
}

impl LoadedConfig {
    /// Configuration with nothing loaded: defaults only.
    pub fn defaults(paths: ConfigPaths) -> Self {
        Self {
            paths,
            project: None,
            server: ServerSettings::default(),
            mcp_servers: BTreeMap::new(),
            config_agents: Vec::new(),
            agent_files: Vec::new(),
            problems: Vec::new(),
            other: Table::new(),
        }
    }

    /// The agent ids configuration defines (tables and files).
    pub fn agent_ids(&self) -> Vec<AgentId> {
        let mut ids: Vec<AgentId> = self
            .config_agents
            .iter()
            .map(|a| a.id.clone())
            .chain(self.agent_files.iter().map(|f| AgentId::from(f.id.as_str())))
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
