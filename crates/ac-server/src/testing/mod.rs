//! **Test support.** Not for production use.
//!
//! [`TestServer`] builds a [`Server`] on the mock driver and an in-memory
//! store (or a store you pass, to test restarts), with one project. A
//! [`TestClient`] is an in-process client over a [`Connection`]: it sends
//! typed requests, waits for their responses, and buffers the events that
//! arrive meanwhile. [`FakeWorkspace`] is an in-memory workspace with
//! checkpoints, for revert and diff tests.
//!
//! Every wait has a long timeout (an hour). Run tests under Tokio's paused
//! clock (`#[tokio::test(start_paused = true)]`): mock scripts then run
//! instantly, and a test that would hang fails with [`TestError::Timeout`]
//! as soon as nothing else can happen.

mod client;
mod machines;
mod workspace;

use std::collections::BTreeMap;
use std::sync::Arc;

use ac_driver_api::{DriverRegistry, MockDriver};
use ac_protocol::driver::McpServer;
use ac_protocol::methods::ServerIdentity;
use ac_protocol::model::Project;
use ac_protocol::{DriverKind, ProjectId};
use ac_store::Store;
use serde_json::{Map, Value};

pub use client::{TestClient, TestError};
pub use machines::MemoryMachines;
pub use workspace::FakeWorkspace;

use crate::config::{AgentDefinition, Limits, ServerConfig};
use crate::conn::PeerInfo;
use crate::error::ServerError;
use crate::server::Server;
use crate::services::{
    Clock, Observer, ProjectDrivers, SystemClock, TelemetryService, UsageService, WorkspaceService,
};
use ac_driver_api::Driver;

/// The id of the default mock agent.
pub const MOCK_AGENT: &str = "mock";

/// A server on the mock driver, with one project.
#[derive(Debug, Clone)]
pub struct TestServer {
    /// The server.
    pub server: Server,
    /// The project every test session can use.
    pub project: Project,
}

/// Builds a [`TestServer`].
#[derive(Default)]
pub struct TestServerBuilder {
    store: Option<Store>,
    agents: Vec<AgentDefinition>,
    limits: Option<Limits>,
    workspace: Option<Arc<dyn WorkspaceService>>,
    observer: Option<Arc<dyn Observer>>,
    clock: Option<Arc<dyn Clock>>,
    usage: Option<Arc<dyn UsageService>>,
    telemetry: Option<Arc<dyn TelemetryService>>,
    drivers: Vec<(String, Arc<dyn Driver>)>,
    project_root: Option<String>,
    namespace: Option<String>,
    config: Option<ServerConfig>,
    no_maintenance: bool,
    background_repair: bool,
    zone: Option<crate::services::usage::LocalZone>,
    identity: Option<ServerIdentity>,
    user_mcp: BTreeMap<String, McpServer>,
    question_drivers: Vec<DriverKind>,
    rule_enforcing: Vec<DriverKind>,
    user_rules: Vec<crate::config::PermissionRule>,
    project_drivers: Option<Arc<dyn ProjectDrivers>>,
    home_dir: Option<String>,
    machines: Option<Arc<dyn crate::relay::MachineConnector>>,
}

/// The home directory a test server has unless told otherwise: a fixed
/// path that does not exist, so no test reads the real one.
pub const TEST_HOME: &str = "/nonexistent/agentcode-test-home";

impl TestServerBuilder {
    /// The home directory `~` means (default: [`TEST_HOME`]). Replaces the
    /// one in [`TestServerBuilder::server_config`] too.
    pub fn home_dir(mut self, home: impl Into<String>) -> Self {
        self.home_dir = Some(home.into());
        self
    }

    /// How relayed machines are reached (default:
    /// [`crate::relay::NoConnector`], which never connects, so no test runs
    /// `ssh`). See [`MemoryMachines`].
    pub fn machine_connector(mut self, c: Arc<dyn crate::relay::MachineConnector>) -> Self {
        self.machines = Some(c);
        self
    }

    /// Uses this store instead of a new in-memory one (reopen a file store
    /// to test a restart).
    pub fn store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    /// Adds a mock agent with these mock settings (see
    /// `ac_driver_api::mock`). Without any, one agent [`MOCK_AGENT`] with
    /// default settings is added.
    pub fn mock_agent(mut self, id: &str, settings: Value) -> Self {
        let settings = match settings {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        self.agents
            .push(AgentDefinition::new(id, ac_driver_api::MOCK_KIND, id).with_settings(settings));
        self
    }

    /// Adds any agent definition.
    pub fn agent(mut self, def: AgentDefinition) -> Self {
        self.agents.push(def);
        self
    }

    /// Replaces the limits.
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = Some(limits);
        self
    }

    /// Sets the workspace service.
    pub fn workspace(mut self, w: Arc<dyn WorkspaceService>) -> Self {
        self.workspace = Some(w);
        self
    }

    /// Sets the observer.
    pub fn observer(mut self, o: Arc<dyn Observer>) -> Self {
        self.observer = Some(o);
        self
    }

    /// Sets the wall clock.
    pub fn clock(mut self, c: Arc<dyn Clock>) -> Self {
        self.clock = Some(c);
        self
    }

    /// Sets the server's identity (default: a fresh random id), so a
    /// recorded session can be the same from run to run.
    pub fn identity(mut self, identity: ServerIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    /// Sets usage accounting.
    pub fn usage(mut self, u: Arc<dyn UsageService>) -> Self {
        self.usage = Some(u);
        self
    }

    /// Sets the telemetry service.
    pub fn telemetry(mut self, t: Arc<dyn TelemetryService>) -> Self {
        self.telemetry = Some(t);
        self
    }

    /// Registers another driver under `kind` (beside the mock), for agents
    /// added with [`TestServerBuilder::agent`].
    pub fn driver(mut self, kind: &str, driver: Arc<dyn Driver>) -> Self {
        self.drivers.push((kind.to_owned(), driver));
        self
    }

    /// The user's MCP servers by name (see
    /// [`crate::ServerBuilder::user_mcp`]).
    pub fn user_mcp(mut self, servers: BTreeMap<String, McpServer>) -> Self {
        self.user_mcp = servers;
        self
    }

    /// Driver kinds that enforce permission rules (see
    /// [`crate::ServerBuilder::rule_enforcing`]).
    pub fn rule_enforcing(mut self, kinds: Vec<DriverKind>) -> Self {
        self.rule_enforcing = kinds;
        self
    }

    /// The user's permission rules (see
    /// [`crate::ServerBuilder::user_rules`]).
    pub fn user_rules(mut self, rules: Vec<crate::config::PermissionRule>) -> Self {
        self.user_rules = rules;
        self
    }

    /// Drivers made for one trusted project (see
    /// [`crate::ServerBuilder::project_drivers`]).
    pub fn project_drivers(mut self, drivers: Arc<dyn ProjectDrivers>) -> Self {
        self.project_drivers = Some(drivers);
        self
    }

    /// Sets the zone usage days are grouped in.
    pub fn usage_zone(mut self, zone: crate::services::usage::LocalZone) -> Self {
        self.zone = Some(zone);
        self
    }

    /// Turns the maintenance timer off.
    pub fn maintenance_off(mut self) -> Self {
        self.no_maintenance = true;
        self
    }

    /// Repairs interrupted sessions in the background (see
    /// [`crate::ServerBuilder::background_repair`]).
    pub fn background_repair(mut self) -> Self {
        self.background_repair = true;
        self
    }

    /// Drivers that implement tool-free Questions sessions.
    pub fn question_drivers(mut self, kinds: Vec<DriverKind>) -> Self {
        self.question_drivers = kinds;
        self
    }

    /// Replaces the server configuration (its `limits` are replaced by
    /// [`TestServerBuilder::limits`] when that is set too).
    pub fn server_config(mut self, config: ServerConfig) -> Self {
        self.config = Some(config);
        self
    }

    /// The project's root directory (default: the system temp directory).
    pub fn project_root(mut self, root: impl Into<String>) -> Self {
        self.project_root = Some(root.into());
        self
    }

    /// Fixes the mock driver's namespace so session ids are reproducible.
    pub fn mock_namespace(mut self, ns: impl Into<String>) -> Self {
        self.namespace = Some(ns.into());
        self
    }

    /// Starts the server and makes sure the project exists.
    pub async fn start(self) -> Result<TestServer, ServerError> {
        let store = match self.store {
            Some(s) => s,
            None => Store::open_in_memory().await?,
        };
        let mock = match &self.namespace {
            Some(ns) => MockDriver::with_namespace(ns),
            None => MockDriver::new(),
        };
        let mut registry = DriverRegistry::new()
            .with(Arc::new(mock))
            .map_err(|source| ServerError::UnknownDriver {
                agent: MOCK_AGENT.to_owned(),
                source,
            })?;
        for (kind, d) in self.drivers {
            registry.register_as(kind.as_str(), d).map_err(|source| {
                ServerError::UnknownDriver {
                    agent: kind.clone(),
                    source,
                }
            })?;
        }
        let mut agents = self.agents;
        if agents.is_empty() {
            agents.push(AgentDefinition::new(
                MOCK_AGENT,
                ac_driver_api::MOCK_KIND,
                "Mock",
            ));
        }
        let mut config = self.config.unwrap_or_else(|| ServerConfig {
            data_dir: "/tmp/agentcode-test".to_owned(),
            config_dir: "/tmp/agentcode-test".to_owned(),
            home_dir: Some(TEST_HOME.to_owned()),
            ..ServerConfig::default()
        });
        if let Some(h) = self.home_dir {
            config.home_dir = Some(h);
        }
        if let Some(l) = self.limits {
            config.limits = l;
        }
        if let Some(id) = self.identity {
            config.identity = id;
        }
        let clock: Arc<dyn Clock> = self.clock.unwrap_or_else(|| Arc::new(SystemClock));
        let mut b = Server::builder(store.clone(), registry)
            .agents(agents)
            .config(config);
        if let Some(w) = self.workspace {
            b = b.workspace(w);
        }
        if let Some(o) = self.observer {
            b = b.observer(o);
        }
        b = b.clock(clock.clone());
        if let Some(z) = self.zone {
            b = b.usage_zone(z);
        }
        if self.no_maintenance {
            b = b.maintenance(false);
        }
        b = b.background_repair(self.background_repair);
        if let Some(u) = self.usage {
            b = b.usage(u);
        }
        b = b
            .user_mcp(self.user_mcp)
            .question_drivers(self.question_drivers)
            .user_rules(self.user_rules)
            .rule_enforcing(self.rule_enforcing);
        if let Some(d) = self.project_drivers {
            b = b.project_drivers(d);
        }
        if let Some(t) = self.telemetry {
            b = b.telemetry(t);
        }
        b = b.machine_connector(
            self.machines
                .unwrap_or_else(|| Arc::new(crate::relay::NoConnector)),
        );
        let server = b.start().await?;
        let root = self
            .project_root
            .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned());
        let project = crate::db::Db::new(store)
            .run(move |s| async move {
                if let Some(p) = s.project_by_root(root.clone()).await? {
                    return Ok(p);
                }
                let p = Project {
                    id: ProjectId::generate(),
                    name: "test".to_owned(),
                    root,
                    git: false,
                    created_at: clock.now(),
                    trusted: false,
                    local_config: false,
                    archived: false,
                    position: None,
                    remote: None,
                    machine_id: None,
                };
                s.insert_project(p.clone()).await?;
                Ok(p)
            })
            .await?;
        Ok(TestServer { server, project })
    }
}

impl TestServer {
    /// A builder with defaults.
    pub fn builder() -> TestServerBuilder {
        TestServerBuilder::default()
    }

    /// A server with one default mock agent.
    pub async fn start() -> Result<Self, ServerError> {
        Self::builder().start().await
    }

    /// A client on a trusted local connection, already initialized.
    pub async fn client(&self) -> Result<TestClient, TestError> {
        let mut c = self.raw_client(PeerInfo::trusted_local());
        c.initialize(None).await?;
        Ok(c)
    }

    /// A client that has not sent `initialize`.
    pub fn raw_client(&self, peer: PeerInfo) -> TestClient {
        TestClient::new(self.server.connect(peer))
    }
}
