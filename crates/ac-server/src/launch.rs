//! [`ServerSetup`]: the one entry point the command-line program calls to
//! build a ready server from loaded configuration.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use ac_server::config::{ConfigPaths, load};
//! use ac_server::launch::ServerSetup;
//!
//! // Before the runtime starts: configuration and the local zone.
//! let config = load(ConfigPaths::from_env()?)?;
//! let zone = config.server.usage_time_zone.resolve();
//! let rt = tokio::runtime::Runtime::new()?;
//! rt.block_on(async {
//!     let store = ac_store::Store::open(config.paths.data_dir.join("agentcode.db")).await?;
//!     let registry = ac_driver_api::DriverRegistry::new(); // the CLI registers drivers
//!     let started = ServerSetup::new(config, store, registry, zone).start().await?;
//!     let _server = started.server;
//!     Ok::<_, Box<dyn std::error::Error>>(())
//! })?;
//! # Ok(()) }
//! ```
//!
//! It persists the server id, applies settings that live in the store,
//! opens telemetry (and starts its counter task and daily tick), builds the
//! agent list (built-in defaults, config tables, agent files), and wires the
//! git workspace and usage accounting in. It opens no sockets and assembles
//! no drivers. A trusted project's own agents are worked out per project by
//! the server, over this list, with the user's MCP servers.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ac_driver_api::DriverRegistry;
use ac_llm::Catalog;
use ac_protocol::methods::{ServerIdentity, TransportInfo};
use ac_protocol::{DriverKind, ProjectId, ServerId, Timestamp};
use ac_store::settings::USAGE_KEEP_AFTER_DELETE;
use ac_store::{SettingKey, Store};
use ac_telemetry::{EnvOverride, Telemetry, TelemetryConfig};
use ac_workspace::WorkspaceOptions;
use time::UtcOffset;

use crate::config::{
    AgentSources, DefaultAgent, LoadedConfig, ServerConfig, default_agents, resolve_agents,
};
use crate::error::ServerError;
use crate::server::Server;
use crate::services::ProjectDrivers;
use crate::services::git::GitWorkspace;
use crate::services::telemetry::{TelemetryMethods, TelemetryObserver};
use crate::services::usage::{CatalogUsage, LocalZone};

/// The stored server id (stable across restarts).
pub const SERVER_ID: SettingKey<String> = SettingKey::new("server.id");

/// What the command-line program passes to start a server.
pub struct ServerSetup {
    /// Loaded configuration.
    pub config: LoadedConfig,
    /// The open store.
    pub store: Store,
    /// The drivers, assembled by the caller.
    pub registry: DriverRegistry,
    /// Dedicated process drivers built with each configured nono policy.
    pub nono_drivers: BTreeMap<ProjectId, DriverRegistry>,
    /// The zone usage days are grouped in, determined before the runtime
    /// started (see [`crate::config::UsageTimeZone::resolve`]).
    pub zone: LocalZone,
    /// The transports the caller listens on, for `server/info`.
    pub transports: Vec<TransportInfo>,
    /// Telemetry's environment switches (default: read from the process).
    pub telemetry_env: EnvOverride,
    /// The model catalog for cost estimates (default: the bundled one).
    pub catalog: Option<Arc<Catalog>>,
    /// Driver kinds that enforce an agent file's permission rules, as
    /// `agent/list` reports them (data; nothing compares names here).
    pub rule_enforcing: Vec<DriverKind>,
    /// Drivers that implement tool-free Questions sessions.
    pub question_drivers: Vec<DriverKind>,
    /// How git runs and `fs/*` limits.
    pub workspace: WorkspaceOptions,
    /// The driver kinds that get a built-in default agent: those that work
    /// with no configuration (default: none). Any other agent comes from
    /// configuration or an agent file.
    pub default_agents: Vec<DefaultAgent>,
    /// Repairs sessions interrupted by the last stop in the background, so
    /// [`ServerSetup::start`] returns (and the caller can accept
    /// connections) at once; a session still being repaired makes its
    /// callers wait (default: on).
    pub background_repair: bool,
    /// Supplies live model provider reconfiguration for the local settings editor.
    pub local_models: Option<Arc<dyn crate::local_models::ModelDrivers>>,
    /// Drivers made for one trusted project (default: none). See
    /// [`ProjectDrivers`].
    pub project_drivers: Option<Arc<dyn ProjectDrivers>>,
    /// Optional delegation detail readers for session/item.
    pub subagent_history: std::collections::BTreeMap<DriverKind, crate::services::SubagentHistory>,
    /// The home directory of the server's user, which a path beginning
    /// with `~` means in `project/add` and `project/browse` (default:
    /// `$HOME` when it is an absolute path, read like the configuration
    /// and data directories; `None` refuses such paths).
    pub home_dir: Option<PathBuf>,
    /// When the program running the server was built, for
    /// `ServerIdentity.built_at` (default: none, since a library cannot
    /// know; the program that serves sets it).
    pub built_at: Option<Timestamp>,
}

impl std::fmt::Debug for ServerSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerSetup").finish_non_exhaustive()
    }
}

/// A started server and what the caller may want from setting it up.
#[derive(Debug)]
pub struct Started {
    /// The server.
    pub server: Server,
    /// Telemetry (for `agentcode telemetry ...` run in-process).
    pub telemetry: Telemetry,
    /// Agents that could not be loaded, as sentences naming the file and
    /// the reason. The others were loaded.
    pub problems: Vec<String>,
}

impl ServerSetup {
    /// A setup with defaults for everything else.
    pub fn new(
        config: LoadedConfig,
        store: Store,
        registry: DriverRegistry,
        zone: LocalZone,
    ) -> Self {
        Self {
            config,
            store,
            registry,
            nono_drivers: BTreeMap::new(),
            zone,
            transports: Vec::new(),
            telemetry_env: EnvOverride::from_env(),
            catalog: None,
            question_drivers: Vec::new(),
            rule_enforcing: Vec::new(),
            workspace: WorkspaceOptions::default(),
            default_agents: Vec::new(),
            background_repair: true,
            project_drivers: None,
            local_models: None,
            subagent_history: Default::default(),
            home_dir: home_from_env(),
            built_at: None,
        }
    }

    /// Builds and starts the server.
    pub async fn start(self) -> Result<Started, ServerError> {
        let Self {
            config,
            store,
            registry,
            mut nono_drivers,
            zone,
            transports,
            telemetry_env,
            catalog,
            question_drivers,
            rule_enforcing,
            workspace,
            default_agents: wanted,
            background_repair,
            project_drivers,
            local_models,
            subagent_history,
            home_dir,
            built_at,
        } = self;
        let mut restricted = BTreeMap::new();
        for (pid, policy) in &config.nono.projects {
            let drivers = nono_drivers
                .remove(pid)
                .ok_or_else(|| ServerError::Config(format!("missing nono drivers for {pid}")))?;
            if store.project(pid.clone()).await?.is_none() {
                return Err(ServerError::Config(format!(
                    "unknown nono project {pid}, check the id from `agentcode projects --all`"
                )));
            }
            restricted.insert(
                pid.clone(),
                crate::server::projects::Restricted {
                    drivers,
                    agents: policy.agents.clone(),
                },
            );
        }
        let id = server_id(&store).await?;
        if let Some(keep) = config.server.usage_keep_after_delete {
            store.set_setting(USAGE_KEEP_AFTER_DELETE, keep).await?;
        }

        let tconfig =
            TelemetryConfig::with_endpoint_setting(config.server.telemetry_endpoint.as_deref())
                .map_err(|e| ServerError::Config(format!("server.telemetry_endpoint: {e}")))?;
        let telemetry = Telemetry::open(store.clone(), tconfig, telemetry_env)
            .await
            .map_err(|e| ServerError::Config(format!("telemetry: {e}")))?;
        let (observer, counter_task) = TelemetryObserver::spawn(telemetry.clone());
        let tick_task = tokio::spawn(telemetry.clone().run());

        let mut problems: Vec<String> = config.problems.iter().map(ToString::to_string).collect();
        let mut sources = AgentSources::from_config(&config, default_agents(&registry, &wanted));
        sources.rule_enforcing = rule_enforcing.clone();
        let (agents, bad) = resolve_agents(&sources);
        problems.extend(bad.iter().map(ToString::to_string));
        let mut agents: Vec<_> = agents
            .into_iter()
            .filter(|a| {
                let known = registry.get(a.driver.as_str()).is_some();
                if !known {
                    problems.push(format!(
                        "agent `{}`: no driver `{}` is registered",
                        a.id, a.driver
                    ));
                }
                known
            })
            .collect();
        for p in &problems {
            tracing::warn!("{p}");
        }

        let usage = match catalog {
            Some(c) => CatalogUsage::new(c),
            None => CatalogUsage::bundled().unwrap_or_else(|e| {
                tracing::warn!(error = %e, "the bundled model catalog did not load; no cost estimates");
                CatalogUsage::without_prices()
            }),
        };
        let data_dir = config.paths.data_dir.clone();
        let editor = local_models.and_then(|drivers| {
            crate::local_models::Editor::new(drivers, &config, &mut agents, &registry)
        });
        let server_config = ServerConfig {
            identity: ServerIdentity {
                id,
                name: config.server.name.clone().unwrap_or_else(default_name),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                built_at,
            },
            data_dir: data_dir.to_string_lossy().into_owned(),
            config_dir: config.paths.config_dir.to_string_lossy().into_owned(),
            home_dir: home_dir
                .filter(|h| h.is_absolute())
                .map(|h| h.to_string_lossy().into_owned()),
            transports,
            usage_offset: match &zone {
                LocalZone::Fixed(o) => *o,
                LocalZone::Rule(_) => UtcOffset::UTC,
            },
            limits: config.server.limits.clone(),
            workflows: config.workflows,
            workflow_editor: config.paths.config_dir.is_absolute()
                && config.paths.config_dir.to_str().is_some(),
        };
        let mut builder = Server::builder(store, registry)
            .local_models(editor)
            .agents(agents)
            .question_drivers(question_drivers)
            .user_mcp(config.mcp_servers.clone())
            .user_rules(config.permission_rules.clone())
            .rule_enforcing(rule_enforcing);
        builder.restricted = restricted;
        for (kind, reader) in subagent_history {
            builder = builder.subagent_history(kind, reader);
        }
        if let Some(d) = project_drivers {
            builder = builder.project_drivers(d);
        }
        #[cfg(server_profiling)]
        let builder = builder.task(tokio::spawn(crate::profile::periodic()));
        let server = builder
            .config(server_config)
            .workspace(Arc::new(GitWorkspace::new(&data_dir, workspace)))
            .usage(Arc::new(usage))
            .telemetry(Arc::new(TelemetryMethods(telemetry.clone())))
            .observer(observer)
            .usage_zone(zone)
            .task(counter_task)
            .task(tick_task)
            .background_repair(background_repair)
            .start()
            .await?;
        Ok(Started {
            server,
            telemetry,
            problems,
        })
    }
}

/// `$HOME`, when it is set to an absolute path.
fn home_from_env() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
}

/// The stored server id, created and stored on first use.
pub async fn server_id(store: &Store) -> Result<ServerId, ServerError> {
    if let Some(s) = store.setting(SERVER_ID).await?
        && let Ok(id) = ServerId::parse(&s)
    {
        return Ok(id);
    }
    let id = ServerId::generate();
    store.set_setting(SERVER_ID, id.to_string()).await?;
    Ok(id)
}

/// The server's name when `[server] name` is not set: the computer's host
/// name, so that where a session runs reads as a computer ("Run on" lists
/// this server by its name beside the machines). `agentcode` when the
/// computer has none worth showing.
fn default_name() -> String {
    #[cfg(unix)]
    {
        let uname = rustix::system::uname();
        let host = uname.nodename().to_string_lossy();
        let host = host.trim();
        if !host.is_empty() && host != "localhost" && host != "(none)" {
            return host.to_owned();
        }
    }
    "agentcode".to_owned()
}
