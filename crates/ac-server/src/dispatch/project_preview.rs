//! The `project/config` answer: what a project's own files define, for a
//! person to review before trusting it. Values of environment variables and
//! headers are never included, only their names; no other driver setting is
//! shown except the command line an agent would run.

use std::sync::Arc;

use ac_protocol::driver::McpServer;
use ac_protocol::methods::{
    McpTransport, ProjectConfigAgent, ProjectConfigMcpServer, ProjectConfigProblem,
    ProjectConfigResult,
};
use ac_protocol::model::Project;
use serde_json::Value;

use crate::config::ProjectAgent;
use crate::config::project::config_rel;
use crate::server::Shared;
use crate::server::projects::ProjectRead;

/// The command line a definition's settings name (`command`, as a list or
/// as one line split on whitespace), if any.
fn command(settings: &serde_json::Map<String, Value>) -> Option<Vec<String>> {
    match settings.get("command")? {
        Value::String(s) => Some(s.split_whitespace().map(str::to_owned).collect()),
        Value::Array(a) => Some(
            a.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect(),
        ),
        _ => None,
    }
}

/// The names of the environment variables a definition's settings set.
fn env_names(settings: &serde_json::Map<String, Value>) -> Vec<String> {
    match settings.get("env") {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn agent(shared: &Arc<Shared>, a: &ProjectAgent) -> ProjectConfigAgent {
    let def = &a.def;
    ProjectConfigAgent {
        id: def.id.clone(),
        file: a.file.clone(),
        driver: a.driver_named.as_deref().map(Into::into),
        name: a.name_named.clone(),
        description: def.description.clone(),
        command: command(&def.settings),
        env: env_names(&def.settings),
        model: def.default_config.model.clone(),
        permission_mode: def.default_config.permission_mode.clone(),
        permission_rules: a.permission_rules,
        mcp: def
            .mcp_servers
            .iter()
            .filter_map(|s| s.name().map(str::to_owned))
            .collect(),
        replaces: shared.agents.get(&def.id).map(|e| e.def.origin.clone()),
    }
}

fn mcp_server(shared: &Arc<Shared>, name: &str, s: &McpServer) -> ProjectConfigMcpServer {
    let mut out = ProjectConfigMcpServer {
        name: name.to_owned(),
        file: config_rel(),
        transport: McpTransport::Stdio,
        command: None,
        cwd: None,
        url: None,
        env: Vec::new(),
        headers: Vec::new(),
        replaces: shared.projects.user_mcp().contains_key(name),
    };
    match s {
        McpServer::Stdio(x) => {
            out.command = Some(x.command.clone());
            out.cwd.clone_from(&x.cwd);
            out.env = x.env.keys().cloned().collect();
        }
        McpServer::Http(x) => {
            out.transport = McpTransport::Http;
            out.url = Some(x.url.clone());
            out.headers = x.headers.keys().cloned().collect();
        }
        McpServer::Sse(x) => {
            out.transport = McpTransport::Sse;
            out.url = Some(x.url.clone());
            out.headers = x.headers.keys().cloned().collect();
        }
        McpServer::Unknown(_) => {}
    }
    out
}

/// The preview of `project`'s files as read.
pub(super) fn preview(
    shared: &Arc<Shared>,
    project: &Project,
    read: ProjectRead,
) -> ProjectConfigResult {
    let ProjectRead { config, agents } = read;
    let mut problems: Vec<ProjectConfigProblem> = config.problems.clone();
    for a in &agents {
        if !shared.projects.known_driver(&a.def.driver) {
            problems.push(ProjectConfigProblem {
                message: format!(
                    "agent `{}` names driver `{}`, which this server does not have; the agent \
                     would not be offered",
                    a.def.id, a.def.driver
                ),
                file: Some(a.file.clone()),
                key: Some(if a.file == config_rel() {
                    format!("agents.{}.driver", a.def.id)
                } else {
                    "driver".to_owned()
                }),
            });
        }
    }
    ProjectConfigResult {
        trusted: project.trusted,
        files: config.files.clone(),
        agents: agents.iter().map(|a| agent(shared, a)).collect(),
        mcp_servers: config
            .mcp
            .iter()
            .map(|(n, s)| mcp_server(shared, n, s))
            .collect(),
        problems,
    }
}
