//! Reading the tables of `config.toml`: key checks, merging, limits,
//! agent tables and MCP servers.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use ac_protocol::driver::{McpHttpServer, McpServer, McpSseServer, McpStdioServer};
use ac_protocol::model::{PermissionMode, SessionConfig};
use serde::Deserialize;
use serde_json::{Map, Value};
use toml::Table;

use super::file::ConfigError;
use super::{AgentDefinition, Limits};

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
    pub(super) fn to_server(&self, name: &str) -> Result<McpServer, String> {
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

pub(super) const OWNED: &[&str] = &["server", "agents", "mcp", "usage"];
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

pub(super) fn read_file(path: &Path) -> Result<Option<Table>, ConfigError> {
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

pub(super) fn unknown(file: &Path, key: String) -> ConfigError {
    ConfigError::UnknownKey {
        file: file.to_owned(),
        key,
    }
}

pub(super) fn invalid(file: &Path, key: &str, message: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        file: file.to_owned(),
        key: key.to_owned(),
        message: message.into(),
    }
}

pub(super) fn sub_table<'t>(
    file: &Path,
    t: &'t Table,
    key: &str,
) -> Result<Option<&'t Table>, ConfigError> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::Table(x)) => Ok(Some(x)),
        Some(_) => Err(invalid(file, key, "must be a table")),
    }
}

/// Checks one file's owned tables for unknown keys.
pub(super) fn check_keys(file: &Path, t: &Table) -> Result<(), ConfigError> {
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
pub(super) fn merge(base: &mut Table, over: Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

pub(super) fn to_json(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => {
            serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number)
        }
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.iter().map(to_json).collect()),
        toml::Value::Table(t) => {
            Value::Object(t.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
        }
    }
}

pub(super) fn opt_str(
    file: &Path,
    t: &Table,
    key: &str,
    path: &str,
) -> Result<Option<String>, ConfigError> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(invalid(file, &format!("{path}.{key}"), "must be a string")),
    }
}

pub(super) fn limits(file: &Path, t: Option<&Table>) -> Result<Limits, ConfigError> {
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
pub(super) fn agent_table(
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
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .filter(|n| n.len() == v.as_array().map_or(0, Vec::len))
            .ok_or_else(|| invalid(file, &format!("{path}.mcp"), "must be a list of names"))?;
        def.mcp_servers =
            resolve_mcp(&names, mcp).map_err(|m| invalid(file, &format!("{path}.mcp"), m))?;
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
