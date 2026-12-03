//! The server's agent list: built-in defaults, then `[agents.*]` tables,
//! then the user's agent files, each replacing an agent with the same id
//! (agents.md sections 1 and 9). A trusted project's own agents are laid
//! over this list per project ([`super::project_agents`]).
//!
//! Defaults are data: the caller says which driver kinds get a default
//! agent (those that work with no configuration), and each gets one named
//! after the driver's descriptor. No driver or agent name is compared
//! here.

use ac_driver_api::DriverRegistry;
use ac_protocol::model::AgentOrigin;
use ac_protocol::{AgentId, DriverKind};
use serde_json::{Map, Value};

use super::AgentDefinition;
use super::agent_file::{AgentFile, AgentFileError};
use super::file::LoadedConfig;

/// A driver kind that gets a default agent, with the settings that agent
/// starts with (for example a default model).
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultAgent {
    /// The driver kind; also the agent's id.
    pub kind: DriverKind,
    /// Driver settings for the agent. Never credentials.
    pub settings: Map<String, Value>,
}

impl DefaultAgent {
    /// A default agent for `kind` with no settings.
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: DriverKind(kind.into()),
            settings: Map::new(),
        }
    }

    /// Builder form: sets the agent's settings.
    pub fn with_settings(mut self, settings: Map<String, Value>) -> Self {
        self.settings = settings;
        self
    }
}

/// One default agent for each of `wanted` whose driver is registered, in
/// the order given: id and driver are the kind, the name is the driver's
/// display name. Kinds not in `wanted` get none, so a fresh install lists
/// only agents that can work without configuration.
pub fn default_agents(registry: &DriverRegistry, wanted: &[DefaultAgent]) -> Vec<AgentDefinition> {
    let mut out: Vec<AgentDefinition> = Vec::new();
    for w in wanted {
        let Some(driver) = registry.get(w.kind.as_str()) else {
            continue;
        };
        if out.iter().any(|d| d.driver == w.kind) {
            continue;
        }
        let name = driver.descriptor().name;
        out.push(
            AgentDefinition::new(w.kind.as_str(), w.kind.as_str(), name)
                .with_settings(w.settings.clone()),
        );
    }
    out
}

/// Where agents come from, lowest precedence first.
#[derive(Debug, Clone, Default)]
pub struct AgentSources {
    /// Built-in defaults (see [`default_agents`]).
    pub defaults: Vec<AgentDefinition>,
    /// `[agents.*]` tables.
    pub config: Vec<AgentDefinition>,
    /// The user's agent files.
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
/// (no driver to take) are returned as problems. Defaults keep their
/// origin; config tables and files are [`AgentOrigin::User`].
pub fn resolve_agents(sources: &AgentSources) -> (Vec<AgentDefinition>, Vec<AgentFileError>) {
    let mut list: Vec<AgentDefinition> = Vec::new();
    for d in &sources.defaults {
        put(&mut list, d.clone());
    }
    for d in &sources.config {
        let mut d = d.clone();
        d.origin = AgentOrigin::User;
        put(&mut list, d);
    }
    let mut problems = Vec::new();
    for f in &sources.files {
        let id = AgentId::from(f.id.as_str());
        let inherit = list.iter().find(|d| d.id == id);
        match f.to_definition(inherit) {
            Ok(mut def) => {
                def.origin = AgentOrigin::User;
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
