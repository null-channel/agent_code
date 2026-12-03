//! The configured agents, their drivers and their latest probe results.

use std::sync::{Arc, Mutex, PoisonError};

use ac_driver_api::protocol::{DriverProbeParams, ProbeReport};
use ac_driver_api::{Driver, DriverRegistry};
use ac_protocol::model::{AgentInfo, Availability};
use ac_protocol::{AgentId, Timestamp};

use crate::config::AgentDefinition;
use crate::error::ServerError;

/// One agent with its driver.
pub(crate) struct AgentEntry {
    pub def: AgentDefinition,
    pub driver: Arc<dyn Driver>,
    probe: Mutex<Option<(ProbeReport, Timestamp)>>,
}

impl AgentEntry {
    /// The agent as `agent/list` describes it.
    pub(crate) fn info(&self) -> AgentInfo {
        let probe = self
            .probe
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let availability = match &probe {
            None => Availability::NotProbed,
            Some((p, _)) if !p.installed => Availability::NotInstalled,
            Some((p, _)) if p.authenticated == Some(false) => Availability::Unauthenticated,
            Some(_) => Availability::Available,
        };
        let (models, config, capabilities) = match &probe {
            Some((p, _)) => (
                p.models.clone(),
                p.config.clone(),
                p.capabilities.clone().unwrap_or_default(),
            ),
            None => Default::default(),
        };
        AgentInfo {
            id: self.def.id.clone(),
            driver: self.def.driver.clone(),
            name: self.def.name.clone(),
            description: self.def.description.clone(),
            availability,
            probed_at: probe.as_ref().map(|(_, t)| *t),
            probe: probe.map(|(p, _)| p),
            models,
            config,
            capabilities,
            permission_rules_enforced: None,
        }
    }

    /// Probes the agent's harness and remembers the result. Returns the
    /// new description and whether it changed.
    pub(crate) async fn probe(&self, now: Timestamp) -> (AgentInfo, bool) {
        let before = self.info();
        let report = self
            .driver
            .probe(&DriverProbeParams {
                agent_id: self.def.id.clone(),
                agent_settings: self.def.settings.clone(),
            })
            .await;
        *self.probe.lock().unwrap_or_else(PoisonError::into_inner) = Some((report, now));
        let after = self.info();
        let changed = AgentInfo {
            probed_at: None,
            ..after.clone()
        } != AgentInfo {
            probed_at: None,
            ..before
        };
        (after, changed)
    }
}

/// Every configured agent, in configuration order.
pub(crate) struct Agents {
    list: Vec<Arc<AgentEntry>>,
}

impl Agents {
    pub(crate) fn new(
        defs: Vec<AgentDefinition>,
        registry: &DriverRegistry,
    ) -> Result<Self, ServerError> {
        let mut list: Vec<Arc<AgentEntry>> = Vec::new();
        for def in defs {
            if list.iter().any(|e| e.def.id == def.id) {
                return Err(ServerError::DuplicateAgent(def.id.0));
            }
            let driver =
                registry
                    .resolve(def.driver.as_str())
                    .map_err(|source| ServerError::UnknownDriver {
                        agent: def.id.0.clone(),
                        source,
                    })?;
            list.push(Arc::new(AgentEntry {
                def,
                driver,
                probe: Mutex::new(None),
            }));
        }
        Ok(Self { list })
    }

    pub(crate) fn get(&self, id: &AgentId) -> Option<Arc<AgentEntry>> {
        self.list.iter().find(|e| e.def.id == *id).cloned()
    }

    pub(crate) fn all(&self) -> &[Arc<AgentEntry>] {
        &self.list
    }
}
