//! The `project/config` answer: what a project's own files define, for a
//! person to review before trusting it. Values of environment variables and
//! headers are never included, only their names; no other driver setting is
//! shown except the command line an agent would run.

use std::sync::Arc;

use ac_protocol::driver::McpServer;
use ac_protocol::methods::{
    McpTransport, PermissionRuleAction, PermissionRuleEffect, ProjectConfigAgent,
    ProjectConfigMcpServer, ProjectConfigProblem, ProjectConfigResult, ProjectConfigRule,
};
use ac_protocol::model::Project;
use serde::Deserialize;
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

/// The settings keys the preview shows (or flags) itself.
const SHOWN_SETTINGS: &[&str] = &["command", "env", crate::config::agent_file::PERMISSIONS_KEY];

/// A problem naming the driver settings of `a` that the preview does not
/// show. Settings are passed to the driver as they are, and some change
/// what runs (a program path, extra arguments, a home directory whose own
/// configuration the program loads), so the person is told they are there
/// and where to read them.
fn hidden_settings(a: &ProjectAgent) -> Option<ProjectConfigProblem> {
    let keys: Vec<String> = a
        .def
        .settings
        .keys()
        .filter(|k| !SHOWN_SETTINGS.contains(&k.as_str()))
        .map(|k| format!("`{k}`"))
        .collect();
    if keys.is_empty() {
        return None;
    }
    Some(ProjectConfigProblem {
        message: format!(
            "agent `{}` also sets driver settings not shown here: {}; they are passed to its \
             driver as written and can change which program runs and how, so read {} before \
             trusting",
            a.def.id,
            keys.join(", "),
            a.file
        ),
        file: Some(a.file.clone()),
        key: Some(if a.file == config_rel() {
            format!("agents.{}", a.def.id)
        } else {
            "settings".to_owned()
        }),
    })
}

/// One of an agent's own rules as written. Read leniently: an action or
/// effect this server does not know is still shown (as written), so the
/// person sees every rule the driver will be given.
#[derive(Deserialize)]
struct AgentRule {
    action: PermissionRuleAction,
    resource: String,
    effect: PermissionRuleEffect,
}

/// The key an agent's setting has in its file, for a problem.
fn agent_key(a: &ProjectAgent, setting: &str) -> String {
    if a.file == config_rel() {
        format!("agents.{}.{setting}", a.def.id)
    } else {
        setting.to_owned()
    }
}

/// The permission rules `a` carries itself (its `permissions` setting), in
/// its order, and a problem naming those that cannot be read.
fn agent_rules(a: &ProjectAgent) -> (Vec<ProjectConfigRule>, Option<ProjectConfigProblem>) {
    let key = crate::config::agent_file::PERMISSIONS_KEY;
    let Some(v) = a.def.settings.get(key) else {
        return (Vec::new(), None);
    };
    let problem = |what: String| ProjectConfigProblem {
        message: format!(
            "agent `{}`: {what}; read {} before trusting",
            a.def.id, a.file
        ),
        file: Some(a.file.clone()),
        key: Some(agent_key(a, key)),
    };
    let Value::Array(list) = v else {
        return (
            Vec::new(),
            Some(problem(format!(
                "`{key}` is not a list of rules, so its rules cannot be shown"
            ))),
        );
    };
    let mut rules = Vec::new();
    let mut bad = Vec::new();
    for (i, r) in list.iter().enumerate() {
        match AgentRule::deserialize(r) {
            Ok(r) => rules.push(ProjectConfigRule {
                file: a.file.clone(),
                action: r.action,
                resource: r.resource,
                effect: r.effect,
            }),
            Err(_) => bad.push((i + 1).to_string()),
        }
    }
    let problem = (!bad.is_empty()).then(|| {
        problem(format!(
            "permission rule {} of `{key}` cannot be read (each needs `action`, `resource` and \
             `effect`), so it is not shown",
            bad.join(", ")
        ))
    });
    (rules, problem)
}

fn agent(shared: &Arc<Shared>, a: &ProjectAgent) -> ProjectConfigAgent {
    let def = &a.def;
    let (rules, unread) = agent_rules(a);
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
        rules,
        rules_incomplete: unread.is_some(),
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
        problems.extend(hidden_settings(a));
        problems.extend(agent_rules(a).1);
        if !shared.projects.known_driver(&a.def.driver) {
            problems.push(ProjectConfigProblem {
                message: format!(
                    "agent `{}` names driver `{}`, which this server does not have; the agent \
                     would not be offered",
                    a.def.id, a.def.driver
                ),
                file: Some(a.file.clone()),
                key: Some(agent_key(a, "driver")),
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
        permission_rules: config
            .permissions
            .iter()
            .map(|r| ProjectConfigRule {
                file: config_rel(),
                action: r.action.clone(),
                resource: r.resource.clone(),
                effect: r.effect.clone(),
            })
            .collect(),
        // Filled by the caller, which knows what was read.
        digest: None,
    }
}
