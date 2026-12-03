//! Agent files (agents.md section 9): Markdown with YAML front matter, in
//! `<project>/.agentcode/agents/` and `<config dir>/agents/`.
//!
//! ```markdown
//! ---
//! description: Reviews a diff for bugs. Never edits files.
//! driver: native
//! model: anthropic/claude-opus-5-5
//! effort: high
//! permission_mode: plan
//! permissions:
//!   - { action: read, resource: "**", effect: allow }
//! mcp: [github]
//! ---
//! You are a code reviewer...
//! ```
//!
//! The file name without `.md` is the agent id. `name`, `description`,
//! `driver`, `model`, `effort`, `permission_mode` and `mcp` are read here;
//! every other key (`permissions`, `mode`, ...) is passed to the driver as
//! settings without interpretation. The body becomes the system prompt. A
//! file without `driver` takes the driver of the agent it overrides.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ac_protocol::driver::McpServer;
use ac_protocol::model::{PermissionMode, SessionConfig};
use serde_json::{Map, Value};

use super::AgentDefinition;

/// The front-matter keys read here; the rest go to the driver.
const KEYS: &[&str] = &[
    "name",
    "description",
    "driver",
    "model",
    "effort",
    "permission_mode",
    "mcp",
];

/// The settings key holding permission rules.
pub const PERMISSIONS_KEY: &str = "permissions";

/// An agent file that could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}: {reason}", path.display())]
pub struct AgentFileError {
    /// The file.
    pub path: PathBuf,
    /// Why.
    pub reason: String,
}

/// One loaded agent file.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentFile {
    /// The agent id (the file name without `.md`).
    pub id: String,
    /// Where it was read from.
    pub path: PathBuf,
    /// The driver kind, when the file names one.
    pub driver: Option<String>,
    /// Display name.
    pub name: Option<String>,
    /// One sentence about the agent.
    pub description: Option<String>,
    /// Default session configuration.
    pub config: SessionConfig,
    /// MCP servers, resolved from `[mcp]` by name.
    pub mcp_servers: Vec<McpServer>,
    /// Everything else in the front matter: the driver's settings.
    pub settings: Map<String, Value>,
    /// The body: the system prompt. Absent when empty.
    pub prompt: Option<String>,
}

impl AgentFile {
    /// True when the file defines permission rules.
    pub fn has_permission_rules(&self) -> bool {
        self.settings.contains_key(PERMISSIONS_KEY)
    }

    /// The agent this file defines. `inherit` is the definition it
    /// overrides, whose driver is used when the file names none.
    pub fn to_definition(
        &self,
        inherit: Option<&AgentDefinition>,
    ) -> Result<AgentDefinition, AgentFileError> {
        let driver = match (&self.driver, inherit) {
            (Some(d), _) => d.clone(),
            (None, Some(i)) => i.driver.to_string(),
            (None, None) => {
                return Err(AgentFileError {
                    path: self.path.clone(),
                    reason: "`driver` is required (no other agent with this id to take it from)"
                        .to_owned(),
                });
            }
        };
        let mut def = AgentDefinition::new(self.id.as_str(), driver, self.id.as_str());
        if let Some(n) = &self.name {
            def.name.clone_from(n);
        } else if let Some(i) = inherit {
            def.name.clone_from(&i.name);
        }
        def.description.clone_from(&self.description);
        def.settings.clone_from(&self.settings);
        def.system_prompt.clone_from(&self.prompt);
        def.default_config = self.config.clone();
        def.mcp_servers.clone_from(&self.mcp_servers);
        Ok(def)
    }
}

/// Splits a file into front matter (if any) and body.
fn split(text: &str) -> Result<(Option<&str>, &str), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return Ok((None, text));
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Ok((Some(&rest[..offset]), &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    if rest[offset..].trim_end() == "---" {
        return Ok((Some(&rest[..offset]), ""));
    }
    Err("the front matter has no closing `---` line".to_owned())
}

fn string(map: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(Value::Number(n)) => Ok(Some(n.to_string())),
        Some(_) => Err(format!("`{key}` must be a string")),
    }
}

/// Parses one agent file's text.
pub fn parse(
    id: &str,
    path: &Path,
    text: &str,
    mcp: &BTreeMap<String, McpServer>,
) -> Result<AgentFile, AgentFileError> {
    let fail = |reason: String| AgentFileError {
        path: path.to_owned(),
        reason,
    };
    let (front, body) = split(text).map_err(fail)?;
    let map: Map<String, Value> = match front {
        None => Map::new(),
        Some(f) if f.trim().is_empty() => Map::new(),
        Some(f) => match serde_yaml_ng::from_str::<Value>(f) {
            Ok(Value::Object(m)) => m,
            Ok(Value::Null) => Map::new(),
            Ok(_) => return Err(fail("the front matter must be a mapping".to_owned())),
            Err(e) => return Err(fail(format!("invalid front matter: {e}"))),
        },
    };
    let mcp_names: Vec<String> = match map.get("mcp") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| fail("`mcp` must be a list of names".to_owned()))?,
        Some(_) => return Err(fail("`mcp` must be a list of names".to_owned())),
    };
    let mcp_servers = super::tables::resolve_mcp(&mcp_names, mcp).map_err(fail)?;
    let prompt = body.trim();
    Ok(AgentFile {
        id: id.to_owned(),
        path: path.to_owned(),
        driver: string(&map, "driver").map_err(fail)?,
        name: string(&map, "name").map_err(fail)?,
        description: string(&map, "description").map_err(fail)?,
        config: SessionConfig {
            model: string(&map, "model").map_err(fail)?,
            effort: string(&map, "effort").map_err(fail)?,
            permission_mode: string(&map, "permission_mode")
                .map_err(fail)?
                .map(|m| PermissionMode::from(m.as_str())),
            ..SessionConfig::default()
        },
        mcp_servers,
        settings: map
            .iter()
            .filter(|(k, _)| !KEYS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        prompt: (!prompt.is_empty()).then(|| prompt.to_owned()),
    })
}

/// Loads every `*.md` file in `dir` (not recursively), sorted by id. A
/// missing directory has no files. Broken files are returned as errors and
/// do not stop the others.
pub fn load_dir(
    dir: &Path,
    mcp: &BTreeMap<String, McpServer>,
) -> (Vec<AgentFile>, Vec<AgentFileError>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (files, errors),
        Err(e) => {
            errors.push(AgentFileError {
                path: dir.to_owned(),
                reason: e.to_string(),
            });
            return (files, errors);
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    paths.sort();
    for path in paths {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            errors.push(AgentFileError {
                path,
                reason: "the file name is not valid UTF-8".to_owned(),
            });
            continue;
        };
        if id.is_empty() || id.starts_with('.') {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => match parse(&id, &path, &text, mcp) {
                Ok(f) => files.push(f),
                Err(e) => errors.push(e),
            },
            Err(e) => errors.push(AgentFileError {
                path,
                reason: e.to_string(),
            }),
        }
    }
    (files, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_front_matter_and_body() {
        assert_eq!(split("hello").unwrap(), (None, "hello"));
        assert_eq!(
            split("---\na: 1\n---\nbody\n").unwrap(),
            (Some("a: 1\n"), "body\n")
        );
        assert_eq!(split("---\na: 1\n---").unwrap(), (Some("a: 1\n"), ""));
        assert!(split("---\na: 1\n").is_err());
    }
}
