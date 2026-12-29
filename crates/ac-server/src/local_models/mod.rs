//! Administrator-managed model endpoints and provider-scoped agents.
//! CONTRACT: server-local extension like workflow/get. Never relay configuration.
mod cloud;
mod edit;
mod settings;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ac_driver_api::Driver;
use ac_llm::{ProviderConfig, Registry};
use ac_protocol::events::{AgentChangedData, EventPayload};
use ac_protocol::model::{AgentInfo, AgentOrigin, Availability, ConfigOption, Scope};
use ac_protocol::{DriverKind, ErrorObject};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use self::settings::{Agent, Provider, check_model};
use crate::config::{AgentDefinition, LoadedConfig};
use crate::dispatch::{Ctx, Reply, ok};
use crate::server::{Shared, agents::AgentEntry};

pub(crate) const METHODS: [&str; 7] = [
    "localModels/get",
    "localModels/setCloud",
    "localModels/test",
    "localModels/setProvider",
    "localModels/removeProvider",
    "localModels/setAgent",
    "localModels/removeAgent",
];

/// Injected by the CLI so the server does not depend on a specific driver.
pub trait ModelDrivers: Send + Sync {
    fn kind(&self) -> DriverKind;
    /// Model input to show while discovery is pending or disabled.
    fn prompt_model(&self) -> ConfigOption;
    /// Built-in tool names that may be offered by this driver.
    fn tools(&self) -> Vec<String>;
    /// Invalidate any project drivers and return the updated global driver.
    fn reload(&self, providers: ProviderConfigs) -> Arc<dyn Driver>;
}

/// Parsed provider settings. Keep these private to the daemon and trusted workers.
pub type ProviderConfigs = BTreeMap<String, ProviderConfig>;

pub fn provider_configs(config: &LoadedConfig, warnings: &mut Vec<String>) -> ProviderConfigs {
    let mut registry = ProviderConfigs::new();
    let Some(providers) = config.other.get("providers") else {
        return registry;
    };
    let Some(providers) = providers.as_table() else {
        warnings.push("[providers] must be a table".into());
        return registry;
    };
    for (id, value) in providers {
        let Ok(cfg): Result<ProviderConfig, _> = value.clone().try_into() else {
            warnings.push(format!("Invalid [providers.{id}] settings"));
            continue;
        };
        if id.trim() != id || id.is_empty() || id.contains('/') {
            warnings.push("Invalid provider ID".into());
            continue;
        }
        registry.insert(id.clone(), cfg);
    }
    registry
}

/// Load providers independently. One missing key must not disable other endpoints.
pub fn registry(configs: &ProviderConfigs, warnings: &mut Vec<String>) -> Registry {
    let mut registry = Registry::new();
    for (id, cfg) in configs {
        match ac_llm::build_provider(cfg) {
            Ok(provider) => registry.insert(id.clone(), cfg.kind, provider),
            Err(e) => warnings.push(format!("[providers.{id}]: {e}")),
        }
    }
    registry
}

pub(crate) struct Editor {
    drivers: Arc<dyn ModelDrivers>,
    state: Mutex<State>,
}

struct State {
    config: LoadedConfig,
    driver: Arc<dyn Driver>,
    kind: DriverKind,
    reserved: BTreeSet<String>,
    version: u64,
    tools: Vec<String>,
}

impl Editor {
    pub(crate) fn kind(&self) -> DriverKind {
        self.drivers.kind()
    }
    /// A trusted project can have a separate driver for its tools and
    /// permissions. Its built-in agent still shares the server's providers.
    pub(crate) fn listed_agent(&self, entry: &AgentEntry, shared: &Shared) -> AgentInfo {
        let mut info = entry.info();
        if entry.def.driver == self.kind()
            && entry.def.origin == AgentOrigin::BuiltIn
            && info.probe.is_none()
        {
            if !entry.is_servers_own()
                && let Some(global) = shared.agents.get(&entry.def.id)
                && global.def.settings == entry.def.settings
            {
                info = global.info();
            }
            if info.probe.is_none() && !entry.def.settings.contains_key("model") {
                info.config = vec![self.drivers.prompt_model()];
            }
        }
        info
    }

    pub fn new(
        drivers: Arc<dyn ModelDrivers>,
        config: &LoadedConfig,
        agents: &mut [AgentDefinition],
        registry: &ac_driver_api::DriverRegistry,
    ) -> Option<Self> {
        let kind = drivers.kind();
        let mut reserved = BTreeSet::from([kind.to_string()]);
        let driver = registry.get(kind.as_str())?;
        for d in agents {
            if d.driver == kind {
                prepare(d);
            }
            if d.origin == AgentOrigin::BuiltIn {
                reserved.insert(d.id.to_string());
            }
        }
        for d in &config.config_agents {
            if Agent::read(d, &kind).is_none() {
                reserved.insert(d.id.to_string());
            }
        }
        reserved.extend(config.agent_files.iter().map(|f| f.id.clone()));
        let tools = drivers.tools();
        Some(Self {
            drivers,
            state: Mutex::new(State {
                config: config.clone(),
                kind,
                reserved,
                version: 0,
                tools,
                driver,
            }),
        })
    }
}

impl State {
    fn provider_settings(&self) -> Option<&toml::Table> {
        self.config.other.get("providers")?.as_table()
    }

    fn providers(&self) -> impl Iterator<Item = (Provider, ProviderConfig)> {
        self.provider_settings()
            .into_iter()
            .flatten()
            .filter_map(|(id, value)| Provider::read(id, value))
    }

    fn agents(&self) -> impl Iterator<Item = Agent> {
        self.config
            .config_agents
            .iter()
            .filter(|d| !self.reserved.contains(d.id.as_str()))
            .filter_map(|d| Agent::read(d, &self.kind))
    }

    fn revision(&self, shared: &Shared) -> String {
        format!(
            "{}:{}:{}",
            shared.config.identity.id, shared.started_at, self.version
        )
    }

    fn snapshot(&self, shared: &Shared, allow_key_entry: bool) -> Result<Reply, ErrorObject> {
        let data = json!({
            "revision": self.revision(shared),
            "providers": self.providers().map(|(data,_)| data).collect::<Vec<_>>(),
            "cloud": self.cloud_snapshot(),
            "allow_key_entry": allow_key_entry,
            "agents": self.agents().collect::<Vec<_>>(),
            "reserved_ids": self.reserved,
            "tools": self.tools,
            "mcp_servers": self.config.mcp_servers.keys().collect::<Vec<_>>(),
        });
        if !crate::fit::fits_in_response(&data) {
            return Err(ErrorObject::invalid_state(
                "The model configuration is too large for Settings.",
            ));
        }
        Ok(Reply::Value(data))
    }

    fn test_config(&self, provider: &Provider) -> Result<ProviderConfig, ErrorObject> {
        if let Some((saved, cfg)) = self.providers().find(|(p, _)| p.id == provider.id)
            && saved.readonly
        {
            let mut submitted = provider.clone();
            submitted.readonly = true;
            if submitted != saved {
                return Err(ErrorObject::invalid_params(
                    "This provider is managed in config.toml.",
                ));
            }
            return Ok(cfg);
        }
        provider.config()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Test {
    provider: Provider,
    model: Option<String>,
}

fn invalid() -> ErrorObject {
    ErrorObject::invalid_params("Invalid model settings.")
}

pub(crate) async fn handle(
    ctx: &Ctx<'_>,
    method: &str,
    params: Value,
) -> Result<Reply, ErrorObject> {
    if !ctx.conn.scopes.contains(&Scope::Admin) {
        return Err(ErrorObject::forbidden(Scope::Admin));
    }
    let allow_key_entry = ctx.conn.peer.allows_key_entry();
    if !allow_key_entry && params.get("api_key").is_some() {
        return Err(ErrorObject::invalid_state(
            "Use a local, SSH or TLS connection to enter an API key.",
        ));
    }
    let shared = ctx.shared;
    let editor = shared.local_models.as_ref().ok_or_else(invalid)?;
    if method == "localModels/get" {
        return editor.state.lock().await.snapshot(shared, allow_key_entry);
    }
    if method == "localModels/test" {
        let Test { provider, model } = serde_json::from_value(params).map_err(|_| invalid())?;
        if let Some(id) = &model {
            check_model(id)?;
        }
        let cfg = editor.state.lock().await.test_config(&provider)?;
        provider.check_auth(&cfg)?;
        let result = ac_llm::test_compatible(&cfg, model.as_deref()).await
            .map_err(|e| ErrorObject::invalid_state(match e {
                ac_llm::LlmError::Authentication(_) | ac_llm::LlmError::Permission(_) => "The model server rejected authentication.",
                ac_llm::LlmError::Network(_) => "Could not reach the model server. Check the address from the daemon's machine.",
                ac_llm::LlmError::Protocol(_) | ac_llm::LlmError::InvalidRequest(_) => "The API did not answer as expected. Check the base URL or enter a model ID manually.",
                _ => "The model server test failed. Check its configuration and try again.",
            }))?;
        return ok(result);
    }
    let (revision, change) = edit::parse(method, params)?;
    let _guard = shared.config_edit.lock().await;
    let mut state = editor.state.lock().await;
    if revision != state.revision(shared) {
        return Err(edit::stale());
    }
    let Some(patch) = state.patch(change, shared)? else {
        return state.snapshot(shared, allow_key_entry);
    };
    let edited_provider = patch.provider_id().map(str::to_owned);
    let old = state.config.clone();
    let (config, providers) = tokio::task::spawn_blocking(move || edit::save(old, patch))
        .await
        .map_err(|_| ErrorObject::internal("Saving model settings failed."))??;
    if let Some(providers) = providers {
        state.driver = editor.drivers.reload(providers);
        shared.projects.forget_probes(&state.kind);
    }
    state.config = config;
    state.version += 1;
    state.apply(shared, edited_provider.as_deref());
    state.snapshot(shared, allow_key_entry)
}

impl State {
    fn apply(&self, shared: &Arc<Shared>, edited_provider: Option<&str>) {
        let mut entries = shared.agents.all();
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        let driver = self.driver.clone();
        entries.retain_mut(|entry| {
            if entry.def.driver != self.kind {
                return true;
            }
            let mut def = entry.def.clone();
            if !self.reserved.contains(def.id.as_str()) {
                let Some(new) = self.config.config_agents.iter().find(|d| d.id == def.id) else {
                    let mut info = entry.info();
                    info.availability = Availability::parse("removed");
                    removed.push(info);
                    return false;
                };
                def = new.clone();
                def.origin = AgentOrigin::User;
                prepare(&mut def);
            }
            let scope = def.settings.get("provider").and_then(Value::as_str);
            let affected = edited_provider.is_some_and(|id| scope.is_none() || scope == Some(id));
            if def != entry.def || affected {
                *entry = Arc::new(AgentEntry::new(def, driver.clone(), None));
                changed.push(entry.clone());
            } else if !Arc::ptr_eq(&driver, &entry.driver) {
                *entry = Arc::new(entry.with_driver(driver.clone()));
            }
            true
        });
        for def in &self.config.config_agents {
            if self.reserved.contains(def.id.as_str()) || entries.iter().any(|e| e.def.id == def.id)
            {
                continue;
            }
            let mut def = def.clone();
            def.origin = AgentOrigin::User;
            prepare(&mut def);
            let entry = Arc::new(AgentEntry::new(def, driver.clone(), None));
            changed.push(entry.clone());
            entries.push(entry);
        }
        shared.agents.replace(entries);
        for agent in removed.into_iter().chain(changed.iter().map(|e| e.info())) {
            shared
                .feed
                .publish(EventPayload::AgentChanged(AgentChangedData { agent }));
        }
        for entry in changed {
            let shared = Arc::downgrade(shared);
            tokio::spawn(async move {
                let Some(server) = shared.upgrade() else {
                    return;
                };
                let timeout = server.config.limits.probe_timeout;
                let now = server.now();
                drop(server);
                let (agent, changed) = entry.probe(now, timeout).await;
                if changed
                    && let Some(server) = shared.upgrade()
                    && server.agents.current(&entry)
                {
                    server
                        .feed
                        .publish(EventPayload::AgentChanged(AgentChangedData { agent }));
                }
            });
        }
    }
}

// DriverProbeParams currently only carries settings, not session defaults.
pub(crate) fn prepare(def: &mut AgentDefinition) {
    if let Some(model) = &def.default_config.model {
        def.settings
            .insert("model".into(), Value::String(model.clone()));
    }
}
