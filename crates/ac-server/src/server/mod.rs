//! [`Server`] and [`ServerBuilder`]: what the server is built from and the
//! state every part of it shares.

pub(crate) mod agents;
pub(crate) mod memory;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ac_driver_api::DriverRegistry;
use ac_protocol::Timestamp;
use ac_store::Store;

use crate::actor::Command;
use crate::config::{AgentDefinition, ServerConfig};
use crate::conn::registry::ConnRegistry;
use crate::conn::{Connection, PeerInfo};
use crate::db::Db;
use crate::dispatch::idempotency::KeyLocks;
use crate::error::ServerError;
use crate::hub::{Feed, Hub};
use crate::services::{
    Clock, CostEstimator, Observer, Services, TelemetryService, WorkspaceService,
};
use agents::Agents;
use memory::SessionMemory;

/// State shared by connections, the dispatcher and session actors.
pub(crate) struct Shared {
    pub config: ServerConfig,
    pub db: Db,
    pub store: Store,
    pub agents: Agents,
    pub services: Services,
    pub hub: Hub,
    pub feed: Feed,
    pub conns: ConnRegistry,
    pub memory: SessionMemory,
    pub key_locks: KeyLocks,
    pub started_at: Timestamp,
    next_conn: AtomicU64,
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
    services: Services,
    config: ServerConfig,
}

impl ServerBuilder {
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

    /// Sets the cost estimator (default: none).
    pub fn cost_estimator(mut self, s: Arc<dyn CostEstimator>) -> Self {
        self.services.cost = s;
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
        let agents = Agents::new(self.agents, &self.registry)?;
        let shared = Arc::new(Shared {
            db: Db::new(self.store.clone()),
            store: self.store,
            config: self.config,
            agents,
            services: self.services,
            hub: Hub::default(),
            feed: Feed::default(),
            conns: ConnRegistry::default(),
            memory: SessionMemory::default(),
            key_locks: KeyLocks::default(),
            started_at: Timestamp::now(),
            next_conn: AtomicU64::new(0),
        });
        crate::actor::recovery::repair(&shared).await?;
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
            services: Services::default(),
            config: ServerConfig::default(),
        }
    }

    /// Opens a connection for a peer. The caller pushes incoming messages
    /// into it and sends what it yields; see [`Connection`]. Must be called
    /// inside a Tokio runtime (it spawns the connection's task).
    pub fn connect(&self, peer: PeerInfo) -> Connection {
        crate::conn::open(&self.shared, peer)
    }

    /// The server's configuration.
    pub fn config(&self) -> &ServerConfig {
        &self.shared.config
    }

    /// The store the server writes to.
    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    /// Probes every agent's harness (as `agent/probe` does for one) and
    /// announces changes on the server feed.
    pub async fn probe_agents(&self) {
        for entry in self.shared.agents.all() {
            let (info, changed) = entry.probe(self.shared.now()).await;
            if changed {
                self.shared
                    .feed
                    .publish(ac_protocol::events::EventPayload::AgentChanged(
                        ac_protocol::events::AgentChangedData { agent: info },
                    ));
            }
        }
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
            if tx.send(Command::Shutdown { reply }).is_ok() {
                waits.push(rx);
            }
        }
        for w in waits {
            let _ = w.await;
        }
    }
}
