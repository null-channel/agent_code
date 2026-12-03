//! A project's own configuration: `<root>/.agentcode/config.toml` and
//! `<root>/.agentcode/agents/*.md`, read only from inside the root.
//!
//! [`read_project`] reads and parses the files and does nothing else. What a
//! project's configuration may set is narrow: `[agents.*]`, `[mcp.*]` and
//! `[permissions]` (rules for the sessions in the project, see
//! [`super::rules`]).
//! Every other table (server settings, providers, drivers, listeners,
//! usage, telemetry, limits) is reported as a problem and ignored, so a
//! project can never change where the server keeps its data, what it
//! listens on, or which providers and keys it uses.
//!
//! Paths are resolved before anything is read: a `.agentcode` directory, an
//! `agents` directory or an agent file that resolves to a place outside the
//! project root is refused and reported. The number of agent files and the
//! size of every file are bounded ([`ProjectFileLimits`]).
//!
//! Whether the project is trusted is not decided here; the server reads a
//! project's files for an untrusted project only to preview them
//! (`project/config`).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use ac_protocol::driver::McpServer;
use ac_protocol::methods::{ProjectConfigFile, ProjectConfigFileKind, ProjectConfigProblem};
use serde::Deserialize;
use toml::Table;

use super::agent_file::{self, AgentFile};
use super::file::ConfigError;
use super::paths::{AGENTS_DIR, CONFIG_FILE, PROJECT_DIR};
use super::rules::{PERMISSIONS_TABLE, PermissionRule, parse_rules};
use super::tables::{McpServerConfig, agent_table};
use super::{AgentDefinition, Limits};

/// The tables a project's `config.toml` may set.
pub const PROJECT_TABLES: &[&str] = &["agents", "mcp", PERMISSIONS_TABLE];

/// How much of a project's `.agentcode/` the server reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectFileLimits {
    /// Agent files read; more are reported and ignored (the first ones by
    /// name are read).
    pub max_agent_files: usize,
    /// The largest file read, in bytes; a larger one is reported and
    /// ignored.
    pub max_file_bytes: usize,
}

impl Default for ProjectFileLimits {
    fn default() -> Self {
        Self {
            max_agent_files: 64,
            max_file_bytes: 128 * 1024,
        }
    }
}

impl From<&Limits> for ProjectFileLimits {
    fn from(l: &Limits) -> Self {
        Self {
            max_agent_files: l.project_agent_files,
            max_file_bytes: l.project_file_bytes,
        }
    }
}

/// An `[agents.<id>]` table from a project's `config.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectTableAgent {
    /// The definition the table gives.
    pub def: AgentDefinition,
    /// The `name` key, when the table sets one.
    pub name: Option<String>,
}

/// An agent file from a project's `.agentcode/agents/`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectAgentFile {
    /// The parsed file. Its `path` is relative to the project root.
    pub file: AgentFile,
    /// The path relative to the root, with `/` separators.
    pub rel: String,
}

/// What a project's `.agentcode/` holds, read and parsed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectConfig {
    /// Every configuration and agent file found, with why it was not
    /// loaded when it was not.
    pub files: Vec<ProjectConfigFile>,
    /// Problems with the configuration as a whole or with one key.
    pub problems: Vec<ProjectConfigProblem>,
    /// `[mcp.*]` servers, by name.
    pub mcp: BTreeMap<String, McpServer>,
    /// `[agents.*]` tables, in id order.
    pub table_agents: Vec<ProjectTableAgent>,
    /// Agent files that parsed, in name order.
    pub agent_files: Vec<ProjectAgentFile>,
    /// `[permissions] rules` that read, in file order (a malformed rule is
    /// a problem and is left out).
    pub permissions: Vec<PermissionRule>,
}

impl ProjectConfig {
    /// True when the root holds a configuration file or agent files.
    pub fn has_files(&self) -> bool {
        !self.files.is_empty()
    }

    /// Marks a file as not loaded.
    pub(crate) fn file_problem(&mut self, rel: &str, problem: String) {
        if let Some(f) = self.files.iter_mut().find(|f| f.path == rel) {
            f.problem.get_or_insert(problem);
        }
    }

    fn problem(&mut self, message: impl Into<String>, file: Option<&str>, key: Option<String>) {
        self.problems.push(ProjectConfigProblem {
            message: message.into(),
            file: file.map(str::to_owned),
            key,
        });
    }
}

/// `.agentcode/config.toml`, relative to the root.
pub fn config_rel() -> String {
    format!("{PROJECT_DIR}/{CONFIG_FILE}")
}

fn agent_rel(name: &str) -> String {
    format!("{PROJECT_DIR}/{AGENTS_DIR}/{name}")
}

/// `path` resolved, when it stays inside `root` (already resolved).
fn inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let resolved = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    if resolved.starts_with(root) {
        Ok(resolved)
    } else {
        Err("it is a symbolic link to a place outside the project; it is not read".to_owned())
    }
}

/// Reads a regular file of at most `max` bytes as UTF-8.
fn read_bounded(path: &Path, max: usize) -> Result<String, String> {
    // Checked before opening: opening a FIFO waits for a writer, which
    // would hang the request (and a blocking thread) for good.
    if !std::fs::metadata(path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("not a regular file".to_owned());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".to_owned());
    }
    let too_big = || format!("larger than {max} bytes; it is not read");
    if meta.len() > max as u64 {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(too_big());
    }
    String::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_owned())
}

/// The `.agentcode` directory, resolved inside the root; `None` when there
/// is none. A problem is recorded when it leads outside.
fn project_dir(root: &Path, out: &mut ProjectConfig) -> Option<(PathBuf, PathBuf)> {
    let root_c = std::fs::canonicalize(root).ok()?;
    let dir = root.join(PROJECT_DIR);
    std::fs::symlink_metadata(&dir).ok()?;
    match inside(&root_c, &dir) {
        Ok(d) if d.is_dir() => Some((root_c, d)),
        Ok(_) => None,
        Err(e) => {
            out.problem(format!("`{PROJECT_DIR}`: {e}"), Some(PROJECT_DIR), None);
            None
        }
    }
}

/// The agent files in `dir`: `(file name, path)` sorted by name, at most
/// `max` of them (a problem is recorded for the rest).
fn agent_paths(
    root_c: &Path,
    pdir: &Path,
    max: usize,
    out: &mut ProjectConfig,
) -> Vec<(String, PathBuf)> {
    let dir = pdir.join(AGENTS_DIR);
    if std::fs::symlink_metadata(&dir).is_err() {
        return Vec::new();
    }
    let rel_dir = format!("{PROJECT_DIR}/{AGENTS_DIR}");
    let dir = match inside(root_c, &dir) {
        Ok(d) => d,
        Err(e) => {
            out.problem(format!("`{rel_dir}`: {e}"), Some(&rel_dir), None);
            return Vec::new();
        }
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for e in entries.filter_map(Result::ok) {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let Some(name) = e.file_name().to_str().map(str::to_owned) else {
            out.problem(
                "an agent file's name is not valid UTF-8; it is not read",
                Some(&rel_dir),
                None,
            );
            continue;
        };
        if name.starts_with('.') || name == ".md" {
            continue;
        }
        found.push((name, path));
    }
    found.sort();
    if found.len() > max {
        out.problem(
            format!(
                "there are {} agent files; only the first {max} by name are read",
                found.len()
            ),
            Some(&rel_dir),
            None,
        );
        found.truncate(max);
    }
    found
}

/// True when the root has a `.agentcode/` directory, inside the root,
/// holding a configuration file or at least one agent file. Reads no file.
pub fn has_project_config(root: &Path) -> bool {
    let mut scratch = ProjectConfig::default();
    let Some((root_c, pdir)) = project_dir(root, &mut scratch) else {
        return false;
    };
    if std::fs::symlink_metadata(pdir.join(CONFIG_FILE)).is_ok() {
        return true;
    }
    // Stops at the first agent file: this runs for every project listed,
    // and a directory with a great many entries must not slow that down.
    let Ok(dir) = inside(&root_c, &pdir.join(AGENTS_DIR)) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        name.ends_with(".md") && !name.starts_with('.')
    })
}

/// Reads and parses a project's own configuration. `user_mcp` are the MCP
/// servers of the user's configuration, which the project's agents may
/// name; a project server with the same name takes their place. Missing
/// files are fine. Synchronous: call it on a blocking thread.
pub fn read_project(
    root: &Path,
    limits: ProjectFileLimits,
    user_mcp: &BTreeMap<String, McpServer>,
) -> ProjectConfig {
    let mut out = ProjectConfig::default();
    let Some((root_c, pdir)) = project_dir(root, &mut out) else {
        return out;
    };
    let mut tables: Option<Table> = None;
    let config = pdir.join(CONFIG_FILE);
    let rel = config_rel();
    if std::fs::symlink_metadata(&config).is_ok() {
        let read = inside(&root_c, &config)
            .and_then(|p| read_bounded(&p, limits.max_file_bytes))
            .and_then(|text| toml::from_str::<Table>(&text).map_err(|e| e.message().to_owned()));
        out.files.push(ProjectConfigFile {
            path: rel.clone(),
            kind: ProjectConfigFileKind::Config,
            problem: read.as_ref().err().cloned(),
        });
        tables = read.ok();
    }
    let mut mcp_all = user_mcp.clone();
    if let Some(t) = tables {
        config_tables(&rel, t, &mut mcp_all, &mut out);
    }
    for (name, path) in agent_paths(&root_c, &pdir, limits.max_agent_files, &mut out) {
        let rel = agent_rel(&name);
        let id = name.trim_end_matches(".md").to_owned();
        let parsed = inside(&root_c, &path)
            .and_then(|p| read_bounded(&p, limits.max_file_bytes))
            .and_then(|text| {
                agent_file::parse(&id, Path::new(&rel), &text, &mcp_all).map_err(|e| e.reason)
            });
        out.files.push(ProjectConfigFile {
            path: rel.clone(),
            kind: ProjectConfigFileKind::Agent,
            problem: parsed.as_ref().err().cloned(),
        });
        if let Ok(file) = parsed {
            out.agent_files.push(ProjectAgentFile { file, rel });
        }
    }
    out
}

/// A configuration error as a message and the key it concerns.
fn split_error(e: ConfigError) -> (String, Option<String>) {
    match e {
        ConfigError::UnknownKey { key, .. } => ("unknown key".to_owned(), Some(key)),
        ConfigError::Invalid { key, message, .. } => (message, Some(key)),
        other => (other.to_string(), None),
    }
}

/// The tables of a project's `config.toml`: `[mcp]` first (agents name its
/// servers), then `[agents]`, then `[permissions]`; anything else is a
/// problem.
fn config_tables(
    rel: &str,
    t: Table,
    mcp_all: &mut BTreeMap<String, McpServer>,
    out: &mut ProjectConfig,
) {
    for key in t.keys().filter(|k| !PROJECT_TABLES.contains(&k.as_str())) {
        out.problem(
            format!(
                "a project's configuration may only set [agents], [mcp] and [permissions]; \
                 `{key}` is ignored"
            ),
            Some(rel),
            Some(key.clone()),
        );
    }
    let table = |name: &str, out: &mut ProjectConfig| match t.get(name) {
        None => None,
        Some(toml::Value::Table(x)) => Some(x.clone()),
        Some(_) => {
            out.problem(
                "must be a table; it is ignored",
                Some(rel),
                Some(name.into()),
            );
            None
        }
    };
    if let Some(mcp) = table("mcp", out) {
        for (name, v) in mcp {
            let key = format!("mcp.{name}");
            let server = McpServerConfig::deserialize(v)
                .map_err(|e| e.to_string())
                .and_then(|c| c.to_server(&name));
            match server {
                Ok(s) => {
                    mcp_all.insert(name.clone(), s.clone());
                    out.mcp.insert(name, s);
                }
                Err(m) => out.problem(format!("{m}; it is ignored"), Some(rel), Some(key)),
            }
        }
    }
    if let Some(agents) = table("agents", out) {
        for (id, v) in agents {
            let key = format!("agents.{id}");
            let Some(at) = v.as_table() else {
                out.problem("must be a table; it is ignored", Some(rel), Some(key));
                continue;
            };
            match agent_table(Path::new(rel), &id, at, mcp_all) {
                Ok(def) => out.table_agents.push(ProjectTableAgent {
                    def,
                    name: at
                        .get("name")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned),
                }),
                Err(e) => {
                    let (message, k) = split_error(e);
                    out.problem(
                        format!("{message}; this agent is ignored"),
                        Some(rel),
                        k.or(Some(key)),
                    );
                }
            }
        }
    }
    if let Some(v) = t.get(PERMISSIONS_TABLE) {
        let (rules, bad) = parse_rules(v);
        for p in bad {
            out.problem(
                format!("{}; it is ignored", p.message),
                Some(rel),
                Some(p.key),
            );
        }
        out.permissions = rules;
    }
}
