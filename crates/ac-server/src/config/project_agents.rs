//! The agents a project's own configuration defines, over the server's
//! agents: `[agents.*]` tables first, then agent files, each replacing an
//! agent with the same id (agents.md sections 1 and 9). An agent file that
//! names no driver takes the driver of the agent it replaces, the project's
//! own table or the server's agent with that id.

use std::collections::BTreeMap;

use ac_protocol::driver::McpServer;
use ac_protocol::model::AgentOrigin;
use ac_protocol::{AgentId, DriverKind};

use super::AgentDefinition;
use super::project::ProjectConfig;

/// One agent a project defines.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectAgent {
    /// The definition, with origin [`AgentOrigin::Project`].
    pub def: AgentDefinition,
    /// The file that defines it, relative to the root: the agent file when
    /// both a table and a file define the id.
    pub file: String,
    /// The driver kind the definition itself names, if any.
    pub driver_named: Option<String>,
    /// The display name the definition itself gives, if any.
    pub name_named: Option<String>,
    /// True when it carries permission rules.
    pub permission_rules: bool,
}

fn put(list: &mut Vec<ProjectAgent>, a: ProjectAgent) {
    match list.iter_mut().find(|x| x.def.id == a.def.id) {
        Some(slot) => *slot = a,
        None => list.push(a),
    }
}

/// The agents `cfg` defines, in definition order (tables, then files), and
/// the agent files that cannot become an agent, as `(path, reason)`.
/// `global` are the server's own agents (for a file that names no driver);
/// `rule_enforcing` the driver kinds that enforce permission rules.
pub fn resolve_project_agents(
    cfg: &ProjectConfig,
    global: &[AgentDefinition],
    rule_enforcing: &[DriverKind],
) -> (Vec<ProjectAgent>, Vec<(String, String)>) {
    let mut list: Vec<ProjectAgent> = Vec::new();
    for t in &cfg.table_agents {
        let mut def = t.def.clone();
        def.origin = AgentOrigin::Project;
        put(
            &mut list,
            ProjectAgent {
                driver_named: Some(def.driver.to_string()),
                name_named: t.name.clone(),
                file: super::project::config_rel(),
                permission_rules: def
                    .settings
                    .contains_key(super::agent_file::PERMISSIONS_KEY),
                def,
            },
        );
    }
    let mut bad = Vec::new();
    for f in &cfg.agent_files {
        let id = AgentId::from(f.file.id.as_str());
        let inherit = list
            .iter()
            .map(|a| &a.def)
            .find(|d| d.id == id)
            .or_else(|| global.iter().find(|d| d.id == id));
        match f.file.to_definition(inherit) {
            Ok(mut def) => {
                let rules = f.file.has_permission_rules();
                if rules {
                    def.permission_rules_enforced = Some(rule_enforcing.contains(&def.driver));
                }
                def.origin = AgentOrigin::Project;
                put(
                    &mut list,
                    ProjectAgent {
                        def,
                        file: f.rel.clone(),
                        driver_named: f.file.driver.clone(),
                        name_named: f.file.name.clone(),
                        permission_rules: rules,
                    },
                );
            }
            Err(e) => bad.push((f.rel.clone(), e.reason)),
        }
    }
    (list, bad)
}

/// `def` with every MCP server it names that `project` also defines
/// replaced by the project's definition.
pub fn with_project_mcp(
    def: &AgentDefinition,
    project: &BTreeMap<String, McpServer>,
) -> AgentDefinition {
    let mut out = def.clone();
    for s in &mut out.mcp_servers {
        if let Some(p) = s.name().and_then(|n| project.get(n)) {
            *s = p.clone();
        }
    }
    out
}
