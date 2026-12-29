//! [`Server`] and [`ServerBuilder`]: what the server is built from and the
//! state every part of it shares.

pub(crate) mod agents;
pub(crate) mod arrange;
pub(crate) mod bindings;
pub(crate) mod browse;
pub(crate) mod memory;
pub(crate) mod projects;
pub(crate) mod repair;
pub(crate) mod session_agent;
pub(crate) mod trust;
pub(crate) mod turn_digests;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ac_driver_api::DriverRegistry;
use ac_protocol::driver::McpServer;
use ac_protocol::{DriverKind, Timestamp};
use ac_store::Store;

use crate::actor::Command;
use crate::config::{AgentDefinition, PermissionRule, ServerConfig};
use crate::conn::registry::ConnRegistry;
use crate::conn::{Connection, PeerInfo};
use crate::db::Db;
use crate::dispatch::idempotency::KeyLocks;
use crate::error::ServerError;
use crate::hub::{Feed, Hub};
use crate::services::usage::LocalZone;
use crate::services::{
    Clock, Observer, ProjectDrivers, Services, TelemetryService, UsageService, WorkspaceService,
};
use agents::Agents;
use bindings::Bindings;
use memory::SessionMemory;
use projects::ProjectAgents;

/// State shared by connections, the dispatcher and session actors.
pub(crate) struct Shared {
    pub config: ServerConfig,
    pub db: Db,
    pub store: Store,
    pub agents: Agents,
    pub local_models: Option<crate::local_models::Editor>,
    pub config_edit: tokio::sync::Mutex<()>,
    pub question_drivers: Vec<DriverKind>,
    /// What trusted projects' own files add, per project.
    pub projects: ProjectAgents,
    /// Sessions created on a project's own agent.
    pub bindings: Bindings,
    pub services: Services,
    pub hub: Hub,
    pub feed: Feed,
    pub conns: ConnRegistry,
    pub memory: SessionMemory,
    pub key_locks: KeyLocks,
    pub started_at: Timestamp,
    /// `usage/summary` and `usage/turns`, with days in the local zone.
    pub usage: ac_usage::UsageQueries,
    /// Failed pairing redemptions across every connection.
    pub pairing: crate::dispatch::pairing::PairingLimiter,
    /// Background tasks (maintenance, telemetry), stopped with the server.
    pub tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Start-up repair's progress; sessions it may still change wait, and
    /// so does loading the configuration of a project it may still change.
    pub repair: Arc<repair::RepairGate>,
    /// The digest each running turn's project configuration started with.
    pub turn_digests: turn_digests::TurnDigests,
    /// Taken by changes to the projects' order and archived flags (see
    /// [`arrange`]).
    pub arrange: tokio::sync::Mutex<()>,
    /// The places `project/browse` reads directories in.
    pub browse: browse::BrowseGate,
    /// The other machines this server relays.
    pub relay: crate::relay::Relay,
    next_conn: AtomicU64,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let tasks = self.tasks.get_mut().unwrap_or_else(PoisonError::into_inner);
        for t in tasks.drain(..) {
            t.abort();
        }
    }
}

impl Shared {
    pub(crate) fn next_conn_id(&self) -> u64 {
        self.next_conn.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.services.clock.now()
    }
}

/// The agentcode server: hub, session actors and method dispatch. Cheap to
/// clone. It opens no sockets: a transport obtains a [`Connection`] with
/// [`Server::connect`] and moves JSON-RPC messages in and out of it.
#[derive(Clone)]
pub struct Server {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("id", &self.shared.config.identity.id)
            .finish_non_exhaustive()
    }
}

/// Builds a [`Server`]. Everything but the store and the driver registry
/// has a default.
pub struct ServerBuilder {
    store: Store,
    registry: DriverRegistry,
    agents: Vec<AgentDefinition>,
    local_models: Option<crate::local_models::Editor>,
    user_mcp: BTreeMap<String, McpServer>,
    question_drivers: Vec<DriverKind>,
    rule_enforcing: Vec<DriverKind>,
    user_rules: Vec<PermissionRule>,
    project_drivers: Option<Arc<dyn ProjectDrivers>>,
    pub(crate) restricted: BTreeMap<ac_protocol::ProjectId, projects::Restricted>,
    services: Services,
    config: ServerConfig,
    zone: Option<LocalZone>,
    maintenance: bool,
    background_repair: bool,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    machines: Option<Arc<dyn crate::relay::MachineConnector>>,
}

impl ServerBuilder {
    /// Register an optional history reader for one driver's delegated tasks.
    pub fn subagent_history(
        mut self,
        kind: DriverKind,
        reader: crate::services::SubagentHistory,
    ) -> Self {
        self.services.subagent_history.insert(kind, reader);
        self
    }

    /// How the relayed machines are reached (default: SSH,
    /// [`crate::relay::SshConnector`]).
    pub fn machine_connector(mut self, c: Arc<dyn crate::relay::MachineConnector>) -> Self {
        self.machines = Some(c);
        self
    }

    /// Repairs sessions interrupted by the last stop in the background
    /// instead of before [`ServerBuilder::start`] returns (default: off).
    /// Connections work at once; a session repair may still change makes
    /// its callers wait until it has been looked at. See
    /// [`Server::wait_repaired`].
    pub fn background_repair(mut self, on: bool) -> Self {
        self.background_repair = on;
        self
    }

    pub(crate) fn local_models(mut self, editor: Option<crate::local_models::Editor>) -> Self {
        self.local_models = editor;
        self
    }

    /// Adds the agents the server offers, in display order.
    pub fn agents(mut self, agents: impl IntoIterator<Item = AgentDefinition>) -> Self {
        self.agents.extend(agents);
        self
    }

    /// Adds one agent.
    pub fn agent(mut self, agent: AgentDefinition) -> Self {
        self.agents.push(agent);
        self
    }

    /// The user's MCP servers by name, which agents a trusted project
    /// defines may name (default: none).
    pub fn user_mcp(mut self, servers: BTreeMap<String, McpServer>) -> Self {
        self.user_mcp = servers;
        self
    }

    /// Driver kinds that enforce an agent file's permission rules, for the
    /// agents a trusted project defines (data; nothing compares names).
    /// Sessions on these kinds are also given the user's and a trusted
    /// project's permission rules (`user_permissions`,
    /// `project_permissions` in their settings).
    pub fn rule_enforcing(mut self, kinds: Vec<DriverKind>) -> Self {
        self.rule_enforcing = kinds;
        self
    }

    /// Drivers that implement tool-free Questions sessions.
    pub fn question_drivers(mut self, kinds: Vec<DriverKind>) -> Self {
        self.question_drivers = kinds;
        self
    }

    /// The user's permission rules (`[permissions]` in the user's
    /// configuration), for every session on a rule-enforcing driver
    /// (default: none).
    pub fn user_rules(mut self, rules: Vec<PermissionRule>) -> Self {
        self.user_rules = rules;
        self
    }

    /// Drivers made for one trusted project (default: none; every project
    /// uses the registered drivers). See [`ProjectDrivers`].
    pub fn project_drivers(mut self, drivers: Arc<dyn ProjectDrivers>) -> Self {
        self.project_drivers = Some(drivers);
        self
    }

    /// Replaces the server's identity, paths and limits.
    pub fn config(mut self, config: ServerConfig) -> Self {
        self.config = config;
        self
    }

    /// Replaces every service at once.
    pub fn services(mut self, services: Services) -> Self {
        self.services = services;
        self
    }

    /// Sets the workspace service (default: no checkpoints).
    pub fn workspace(mut self, s: Arc<dyn WorkspaceService>) -> Self {
        self.services.workspace = s;
        self
    }

    /// Sets usage accounting (default: reported costs only, no estimates).
    pub fn usage(mut self, s: Arc<dyn UsageService>) -> Self {
        self.services.usage = s;
        self
    }

    /// The zone `usage/summary` groups days in (default: the fixed offset
    /// [`ServerConfig::usage_offset`]). Determine it before the async
    /// runtime starts ([`LocalZone::detect`] needs a single thread).
    pub fn usage_zone(mut self, zone: LocalZone) -> Self {
        self.zone = Some(zone);
        self
    }

    /// Archives old sessions on start and runs store maintenance on a timer (default: on). See
    /// [`crate::Limits::maintenance_interval`].
    pub fn maintenance(mut self, on: bool) -> Self {
        self.maintenance = on;
        self
    }

    /// A background task to stop when the server is dropped.
    pub fn task(mut self, task: tokio::task::JoinHandle<()>) -> Self {
        self.tasks.push(task);
        self
    }

    /// Sets the telemetry service (default: off and unavailable).
    pub fn telemetry(mut self, s: Arc<dyn TelemetryService>) -> Self {
        self.services.telemetry = s;
        self
    }

    /// Sets the observer (default: no-op).
    pub fn observer(mut self, s: Arc<dyn Observer>) -> Self {
        self.services.observer = s;
        self
    }

    /// Sets the wall clock (default: the system clock).
    pub fn clock(mut self, s: Arc<dyn Clock>) -> Self {
        self.services.clock = s;
        self
    }

    /// Checks the agents against the registry, repairs sessions that were
    /// in the middle of a turn when the process last stopped, and returns
    /// the running server.
    pub async fn start(self) -> Result<Server, ServerError> {
        let model_driver = self.local_models.as_ref().map(|editor| editor.kind());
        let agents = match Agents::new(self.agents, &self.registry, model_driver) {
            Ok(a) => a,
            Err(e) => {
                // A dropped JoinHandle would leave its task running.
                for t in &self.tasks {
                    t.abort();
                }
                return Err(e);
            }
        };
        let zone = self
            .zone
            .unwrap_or(LocalZone::Fixed(self.config.usage_offset));
        let pairing = crate::dispatch::pairing::PairingLimiter::new(&self.config.limits);
        let repair = Arc::new(repair::RepairGate::new());
        let projects = ProjectAgents::new(
            self.registry.clone(),
            self.user_mcp,
            self.rule_enforcing,
            self.project_drivers,
            self.restricted,
            (&self.config.limits).into(),
        )
        .with_user_rules(self.user_rules)
        .with_repair(repair.clone());
        let tasks = self.tasks;
        let hooks = crate::workflows::Hooks::new();
        let feed = Feed::new(self.services.clock.clone(), hooks);
        let started_at = self.services.clock.now();
        let browse = browse::BrowseGate::new(self.config.limits.browse_concurrent);
        let shared = Arc::new(Shared {
            usage: ac_usage::UsageQueries::new(self.store.clone(), zone),
            pairing,
            tasks: Mutex::new(tasks),
            db: Db::with_observer(self.store.clone(), self.services.observer.clone()),
            store: self.store,
            config: self.config,
            agents,
            local_models: self.local_models,
            config_edit: tokio::sync::Mutex::new(()),
            question_drivers: self.question_drivers,
            projects,
            bindings: Bindings::default(),
            services: self.services,
            hub: Hub::default(),
            feed,
            conns: ConnRegistry::default(),
            memory: SessionMemory::default(),
            key_locks: KeyLocks::default(),
            started_at,
            repair,
            turn_digests: turn_digests::TurnDigests::default(),
            arrange: tokio::sync::Mutex::new(()),
            browse,
            relay: crate::relay::Relay::new(
                self.machines
                    .unwrap_or_else(|| Arc::new(crate::relay::SshConnector::default())),
            ),
            next_conn: AtomicU64::new(0),
        });
        shared
            .feed
            .hooks
            .configure(&shared, &shared.config.workflows);
        let archive_before = self
            .maintenance
            .then(|| crate::maintenance::archive_cutoff(started_at));
        if self.background_repair {
            let s = shared.clone();
            let task = tokio::spawn(async move {
                if let Err(e) = crate::actor::recovery::repair(&s, archive_before).await {
                    tracing::error!(error = %e, "start-up repair failed");
                    give_up_repair(&s).await;
                }
                s.repair.finish();
            });
            shared
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
        } else {
            let r = crate::actor::recovery::repair(&shared, archive_before).await;
            if r.is_err() {
                give_up_repair(&shared).await;
            }
            shared.repair.finish();
            r?;
        }
        crate::relay::start(&shared).await;
        if self.maintenance {
            let task = crate::maintenance::spawn(&shared);
            shared
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
        }
        Ok(Server { shared })
    }
}

impl Server {
    /// Starts building a server on a store and a driver registry.
    pub fn builder(store: Store, registry: DriverRegistry) -> ServerBuilder {
        ServerBuilder {
            store,
            registry,
            agents: Vec::new(),
            local_models: None,
            user_mcp: BTreeMap::new(),
            question_drivers: Vec::new(),
            rule_enforcing: Vec::new(),
            user_rules: Vec::new(),
            project_drivers: None,
            restricted: BTreeMap::new(),
            services: Services::default(),
            config: ServerConfig::default(),
            zone: None,
            maintenance: true,
            background_repair: false,
            tasks: Vec::new(),
            machines: None,
        }
    }

    /// Opens a connection for a peer. The caller pushes incoming messages
    /// into it and sends what it yields; see [`Connection`]. Must be called
    /// inside a Tokio runtime (it spawns the connection's task).
    pub fn connect(&self, peer: PeerInfo) -> Connection {
        crate::conn::open(&self.shared, peer)
    }

    /// The server's startup configuration. Workflow edits apply to the live hooks.
    pub fn config(&self) -> &ServerConfig {
        &self.shared.config
    }

    /// The store the server writes to.
    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    /// Runs one round of store maintenance now (what the timer does).
    pub async fn run_maintenance(&self) {
        crate::maintenance::run_once(&self.shared).await;
    }

    /// Probes every agent's harness (as `agent/probe` does for one), all at
    /// once, and announces each change on the server feed as it arrives.
    pub async fn probe_agents(&self) {
        let timeout = self.shared.config.limits.probe_timeout;
        let probes = self
            .shared
            .agents
            .all()
            .into_iter()
            .map(|entry| async move {
                let (info, changed) = entry.probe(self.shared.now(), timeout).await;
                if changed && self.shared.agents.current(&entry) {
                    self.shared
                        .feed
                        .publish(ac_protocol::events::EventPayload::AgentChanged(
                            ac_protocol::events::AgentChangedData { agent: info },
                        ));
                }
            });
        futures::future::join_all(probes).await;
    }

    /// Waits until start-up repair has finished (at once unless the server
    /// was built with [`ServerBuilder::background_repair`]).
    pub async fn wait_repaired(&self) {
        self.shared.repair.wait_all().await;
    }

    /// How many of this server's connections receive the events of a
    /// session on another machine.
    pub fn relayed_receivers(&self, session: &ac_protocol::SessionId) -> usize {
        self.shared.relay.receivers_of(session)
    }

    /// The number of live session actors (for diagnostics and tests).
    pub fn live_sessions(&self) -> usize {
        self.shared.hub.all().len()
    }

    /// Stops every session actor, closing driver sessions cleanly. Running
    /// turns are ended by their drivers as an interrupt would; the store is
    /// left consistent. Connections stay open.
    pub async fn shutdown(&self) {
        let mut waits = Vec::new();
        for (_, tx) in self.shared.hub.all() {
            let (reply, rx) = tokio::sync::oneshot::channel();
            if tx.send(Command::Shutdown { reply }).await.is_ok() {
                waits.push(rx);
            }
        }
        for w in waits {
            let _ = w.await;
        }
        #[cfg(server_profiling)]
        crate::profile::report();
    }
}

/// Start-up repair failed before it checked every interrupted turn: the
/// projects of those it did not check cannot be shown to be unchanged, so
/// their trust is suspended (fails closed) before anything waiting on them
/// may load their configuration.
async fn give_up_repair(shared: &Arc<Shared>) {
    for pid in shared.repair.unchecked_projects() {
        tracing::warn!(project = %pid, "start-up repair did not check an interrupted turn; suspending the project's trust");
        if let Err(e) = trust::set_trust(
            shared,
            &pid,
            false,
            ac_protocol::events::ProjectChangeReason::SuspendedUnchecked,
            None,
        )
        .await
        {
            tracing::warn!(error = %e.message, "suspending a project's trust failed");
        }
    }
}
