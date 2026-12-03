//! The agent list: built-in defaults, then `[agents.*]` tables, then the
//! user's agent files, then the project's, each replacing an agent with
//! the same id (agents.md sections 1 and 9).
//!
//! Defaults are data: one agent per registered driver kind, named after
//! the driver's descriptor, so a fresh install with a driver registered
//! has an agent to pick. No driver or agent name is compared here.

use ac_driver_api::DriverRegistry;
use ac_protocol::{AgentId, DriverKind};

use super::AgentDefinition;
use super::agent_file::{AgentFile, AgentFileError};
use super::file::LoadedConfig;

/// One default agent per driver kind in `registry`: id and driver are the
/// kind, the name is the driver's display name.
pub fn default_agents(registry: &DriverRegistry) -> Vec<AgentDefinition> {
    registry
        .kinds()
        .filter_map(|kind| {
            let name = registry.get(kind.as_str())?.descriptor().name;
            Some(AgentDefinition::new(kind.as_str(), kind.as_str(), name))
        })
        .collect()
}

/// Where agents come from, lowest precedence first.
#[derive(Debug, Clone, Default)]
pub struct AgentSources {
    /// Built-in defaults (see [`default_agents`]).
    pub defaults: Vec<AgentDefinition>,
    /// `[agents.*]` tables.
    pub config: Vec<AgentDefinition>,
    /// Agent files, user's then project's.
    pub files: Vec<AgentFile>,
    /// Driver kinds that enforce an agent file's permission rules (data
    /// from the caller; reported in `agent/list`).
    pub rule_enforcing: Vec<DriverKind>,
}

impl AgentSources {
    /// The sources in a loaded configuration, over `defaults`.
    pub fn from_config(config: &LoadedConfig, defaults: Vec<AgentDefinition>) -> Self {
        Self {
            defaults,
            config: config.config_agents.clone(),
            files: config.agent_files.clone(),
            rule_enforcing: Vec::new(),
        }
    }
}

fn put(list: &mut Vec<AgentDefinition>, def: AgentDefinition) {
    match list.iter_mut().find(|d| d.id == def.id) {
        Some(slot) => *slot = def,
        None => list.push(def),
    }
}

/// The final agent list, in order: defaults first (as overridden), then new
/// agents in the order they were defined. Files that cannot become an agent
/// (no driver to take) are returned as problems.
pub fn resolve_agents(sources: &AgentSources) -> (Vec<AgentDefinition>, Vec<AgentFileError>) {
    let mut list: Vec<AgentDefinition> = Vec::new();
    for d in sources.defaults.iter().chain(&sources.config) {
        put(&mut list, d.clone());
    }
    let mut problems = Vec::new();
    for f in &sources.files {
        let id = AgentId::from(f.id.as_str());
        let inherit = list.iter().find(|d| d.id == id);
        match f.to_definition(inherit) {
            Ok(mut def) => {
                if f.has_permission_rules() {
                    def.permission_rules_enforced =
                        Some(sources.rule_enforcing.contains(&def.driver));
                }
                put(&mut list, def);
            }
            Err(e) => problems.push(e),
        }
    }
    (list, problems)
}
