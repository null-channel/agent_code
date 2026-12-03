//! The configured agents, their drivers and their latest probe results.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ac_driver_api::protocol::{DriverProbeParams, ProbeReport};
use ac_driver_api::{Driver, DriverRegistry};
use ac_protocol::model::{AgentInfo, Availability, Billing};
use ac_protocol::{AgentId, ProjectId, Timestamp};

use crate::config::AgentDefinition;
use crate::error::ServerError;

/// A client's `agent/probe` (read scope) within this long of the last
/// finished probe gets that probe's result instead of starting another:
/// a probe starts the agent's program, so a read-only token must not be
/// able to start them without bound.
pub(crate) const PROBE_COOLDOWN: Duration = Duration::from_secs(5);

/// One agent with its driver.
pub(crate) struct AgentEntry {
    pub def: AgentDefinition,
    pub driver: Arc<dyn Driver>,
    /// The project whose own configuration this entry depends on: an agent
    /// the project defines, or a server agent as it runs in that project
    /// (with the project's MCP servers or a driver made for the project).
    /// `None` for the server's own agents.
    pub scope: Option<ProjectId>,
    probe: Mutex<Option<(ProbeReport, Timestamp)>>,
    /// Held while probing, so probes of one agent never overlap; holds
    /// when the last one finished.
    probing: tokio::sync::Mutex<Option<tokio::time::Instant>>,
}

impl AgentEntry {
    pub(crate) fn new(
        def: AgentDefinition,
        driver: Arc<dyn Driver>,
        scope: Option<ProjectId>,
    ) -> Self {
        Self {
            def,
            driver,
            scope,
            probe: Mutex::new(None),
            probing: tokio::sync::Mutex::new(None),
        }
    }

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
            permission_rules_enforced: self.def.permission_rules_enforced,
            origin: Some(self.def.origin.clone()),
        }
    }

    /// How the agent bills, as its last probe said.
    pub(crate) fn billing(&self) -> Option<Billing> {
        self.probe
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|(p, _)| p.billing.clone())
    }

    /// Probes the agent's harness and remembers the result. Returns the
    /// new description and whether it changed.
    /// A probe that takes longer than `timeout` reports the agent as not
    /// installed, saying it timed out.
    pub(crate) async fn probe(&self, now: Timestamp, timeout: Duration) -> (AgentInfo, bool) {
        let mut last = self.probing.lock().await;
        let result = self.probe_now(now, timeout).await;
        *last = Some(tokio::time::Instant::now());
        result
    }

    /// [`Self::probe`] for a client: joins a probe in progress, and within
    /// [`PROBE_COOLDOWN`] of the last one returns its result unchanged.
    pub(crate) async fn probe_for_client(
        &self,
        now: Timestamp,
        timeout: Duration,
    ) -> (AgentInfo, bool) {
        let mut last = self.probing.lock().await;
        if last.is_some_and(|t| t.elapsed() < PROBE_COOLDOWN) {
            return (self.info(), false);
        }
        let result = self.probe_now(now, timeout).await;
        *last = Some(tokio::time::Instant::now());
        result
    }

    async fn probe_now(&self, now: Timestamp, timeout: Duration) -> (AgentInfo, bool) {
        let before = self.info();
        let params = DriverProbeParams {
            agent_id: self.def.id.clone(),
            agent_settings: self.def.settings.clone(),
        };
        let report = match tokio::time::timeout(timeout, self.driver.probe(&params)).await {
            Ok(r) => r,
            Err(_) => ProbeReport {
                installed: false,
                message: Some(format!(
                    "the check did not finish within {}s",
                    timeout.as_secs()
                )),
                ..ProbeReport::default()
            },
        };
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
            let driver = registry.resolve(def.driver.as_str()).map_err(|source| {
                ServerError::UnknownDriver {
                    agent: def.id.0.clone(),
                    source,
                }
            })?;
            list.push(Arc::new(AgentEntry::new(def, driver, None)));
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
