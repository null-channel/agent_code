//! The configured agents, their drivers and their latest probe results.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ac_driver_api::protocol::{DriverProbeParams, ProbeReport};
use ac_driver_api::{Driver, DriverRegistry};
use ac_protocol::model::{AgentInfo, Availability, Billing};
use ac_protocol::{AgentId, DriverKind, ProjectId, Timestamp};

use crate::config::{AgentDefinition, relative_command};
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
    /// Where a probe starts the agent's program: the project's root for a
    /// scoped entry. `None`: no directory applies, and an agent whose
    /// command line is relative is not started at all (see
    /// [`not_checkable`]).
    cwd: Option<String>,
    probe: Mutex<Option<Probed>>,
    /// Held while probing, so probes of one agent never overlap; holds
    /// when the last one finished.
    probing: tokio::sync::Mutex<Option<tokio::time::Instant>>,
}

/// A probe's result as the server keeps it.
#[derive(Debug, Clone)]
struct Probed {
    report: ProbeReport,
    at: Timestamp,
    /// The check started the program but got no answer from it (it timed
    /// out, or the driver said so; see [`learned_nothing`]).
    failed: bool,
    /// Nothing was started: the report only says why ([`not_checkable`]).
    unchecked: bool,
}

/// Why an agent whose command line is relative is not checked when no
/// directory applies, or `None` when it can be. A relative command is
/// resolved in each session's own directory; started in the server's own
/// working directory instead, a probe could run a different program than
/// any session would, so nothing is started.
fn not_checkable(settings: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let rel = relative_command(settings)?;
    Some(format!(
        "its command `{rel}` is relative: it is resolved in each session's own directory, so \
         it is not started to check it here; give an absolute path to make it checkable"
    ))
}

/// True when a report says the program is installed yet carries a message
/// and neither a sign-in state nor capabilities: the check started it but
/// learned nothing from it (it exited, crashed or never answered). Such an
/// agent is reported as failing (`error`) with the message, not as
/// available.
fn learned_nothing(p: &ProbeReport) -> bool {
    p.installed && p.message.is_some() && p.authenticated.is_none() && p.capabilities.is_none()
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
            cwd: None,
            probe: Mutex::new(None),
            probing: tokio::sync::Mutex::new(None),
        }
    }

    /// Preserve the last known probe for an otherwise unchanged agent when
    /// an unrelated endpoint is added to the registry.
    pub(crate) fn with_driver(&self, driver: Arc<dyn Driver>) -> Self {
        let mut entry = Self::new(self.def.clone(), driver, None);
        entry.probe = Mutex::new(
            self.probe
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        );
        entry
    }

    /// Builder form: probes start the agent's program in `cwd`.
    pub(crate) fn with_cwd(mut self, cwd: String) -> Self {
        self.cwd = Some(cwd);
        self
    }

    /// The agent as `agent/list` describes it.
    pub(crate) fn info(&self) -> AgentInfo {
        let probe = self
            .probe
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .map(|p| (p.report, p.at, p.failed, p.unchecked));
        let availability = match &probe {
            None | Some((_, _, _, true)) => Availability::NotProbed,
            Some((_, _, true, _)) => Availability::Error,
            Some((p, _, _, _)) if !p.installed => Availability::NotInstalled,
            Some((p, _, _, _)) if p.authenticated == Some(false) => Availability::Unauthenticated,
            Some(_) => Availability::Available,
        };
        let probe = probe.map(|(p, t, _, _)| (p, t));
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
            .and_then(|p| p.report.billing.clone())
    }

    /// Probes the agent's harness and remembers the result. Returns the
    /// new description and whether it changed.
    /// A probe that takes longer than `timeout` reports the agent as
    /// failing (`error`), saying it timed out.
    pub(crate) async fn probe(&self, now: Timestamp, timeout: Duration) -> (AgentInfo, bool) {
        let mut last = crate::probes::profile_async_lock!(PROBE, self.probing);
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
        let mut last = crate::probes::profile_async_lock!(PROBE, self.probing);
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
            cwd: self.cwd.clone(),
        };
        let unchecked = match &self.cwd {
            Some(_) => None,
            None => not_checkable(&self.def.settings),
        };
        let (report, failed) = match &unchecked {
            Some(message) => (
                ProbeReport {
                    installed: false,
                    message: Some(message.clone()),
                    ..ProbeReport::default()
                },
                false,
            ),
            None => self.probe_driver(&params, timeout).await,
        };
        *self.probe.lock().unwrap_or_else(PoisonError::into_inner) = Some(Probed {
            report,
            at: now,
            failed,
            unchecked: unchecked.is_some(),
        });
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

    /// Asks the driver, within `timeout`: the report, and whether the check
    /// started the program but learned nothing (or timed out).
    async fn probe_driver(
        &self,
        params: &DriverProbeParams,
        timeout: Duration,
    ) -> (ProbeReport, bool) {
        match tokio::time::timeout(timeout, self.driver.probe(params)).await {
            Ok(r) => {
                let failed = learned_nothing(&r);
                (r, failed)
            }
            Err(_) => (
                ProbeReport {
                    installed: false,
                    message: Some(format!(
                        "the check did not finish within {}s: the agent's program did not answer",
                        timeout.as_secs()
                    )),
                    ..ProbeReport::default()
                },
                true,
            ),
        }
    }

    /// True for one of the server's own entries (what `agent/list` without
    /// a project lists and the server feed announces), not one made for a
    /// project.
    pub(crate) fn is_servers_own(&self) -> bool {
        self.scope.is_none() && self.cwd.is_none()
    }

    /// True when a probe of this entry would start nothing because its
    /// command line is relative and no directory applies.
    pub(crate) fn needs_directory(&self) -> bool {
        self.cwd.is_none() && not_checkable(&self.def.settings).is_some()
    }
}

/// Every configured agent, in configuration order.
pub(crate) struct Agents {
    model_driver: Option<DriverKind>,
    list: Mutex<Vec<Arc<AgentEntry>>>,
}

impl Agents {
    pub(crate) fn new(
        defs: Vec<AgentDefinition>,
        registry: &DriverRegistry,
        model_driver: Option<DriverKind>,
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
        Ok(Self {
            list: Mutex::new(list),
            model_driver,
        })
    }

    pub(crate) fn get(&self, id: &AgentId) -> Option<Arc<AgentEntry>> {
        self.list
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|e| e.def.id == *id)
            .cloned()
    }

    pub(crate) fn all(&self) -> Vec<Arc<AgentEntry>> {
        self.list
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn provider_scoped(&self, def: &AgentDefinition) -> bool {
        self.model_driver.as_ref() == Some(&def.driver) && def.settings.contains_key("provider")
    }

    pub(crate) fn current(&self, entry: &Arc<AgentEntry>) -> bool {
        self.get(&entry.def.id)
            .is_some_and(|e| Arc::ptr_eq(entry, &e))
    }

    /// Open sessions keep their old Arc. New lookups see the complete update.
    pub(crate) fn replace(&self, list: Vec<Arc<AgentEntry>>) {
        *self.list.lock().unwrap_or_else(PoisonError::into_inner) = list;
    }
}
