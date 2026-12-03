//! Assembling the driver registry. This is the one place driver kinds are
//! named: each built-in driver is registered here, and the server and
//! everything else find drivers by the kind configuration gives.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use ac_agent::{NATIVE_KIND, NativeDriver, NativeDriverConfig};
use ac_driver_acp::AcpDriver;
use ac_driver_api::{DriverRegistry, MockDriver};
use ac_driver_codex::CodexDriver;
use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_llm::{Catalog, ProviderConfig, Registry};
use ac_protocol::DriverKind;
use ac_server::config::{AgentFile, LoadedConfig};
use serde_json::{Map, Value};

use crate::claude::{self, ClaudeBridge};
use crate::error::{CliError, CliResult};

/// The kind the Claude bridge is registered under.
pub const CLAUDE_KIND: &str = "claude"; // lint:allow(driver-name)

/// The assembled drivers, plus handles the server needs at shutdown.
pub struct Drivers {
    /// The registry for the server.
    pub registry: DriverRegistry,
    /// Out-of-process hosts, shut down when the server stops.
    pub hosts: Vec<Arc<ExtDriver>>,
    /// Driver kinds that enforce an agent file's permission rules.
    pub rule_enforcing: Vec<DriverKind>,
    /// Warnings about configuration that did not apply.
    pub warnings: Vec<String>,
    /// How the Claude driver is run.
    pub claude: ClaudeBridge,
}

/// Builds every built-in driver, and the mock driver when asked.
pub fn assemble(
    config: &LoadedConfig,
    catalog: &Catalog,
    state_dir: &Path,
    mock: bool,
) -> CliResult<Drivers> {
    let mut warnings = Vec::new();
    let mut registry = DriverRegistry::new();
    let reg = |r: &mut DriverRegistry, d: Arc<dyn ac_driver_api::Driver>| {
        r.register(d).map_err(|e| CliError::new(e.to_string()))
    };

    reg(&mut registry, Arc::new(CodexDriver::new()))?;
    reg(&mut registry, Arc::new(AcpDriver::new()))?;

    let ext = Arc::new(ExtDriver::new());
    reg(&mut registry, ext.clone())?;

    let bridge = claude::locate(&config.other);
    let claude = Arc::new(ExtDriver::with_options(ExtDriverOptions {
        kind: DriverKind::from(CLAUDE_KIND), // lint:allow(driver-name)
        name: "Claude".to_owned(),
        default_command: Some(bridge.command()),
        ..ExtDriverOptions::default()
    }));
    reg(&mut registry, claude.clone())?;

    let providers = match providers(config) {
        Ok(p) => p,
        Err(e) => {
            warnings.push(e);
            Registry::new()
        }
    };
    let (agents, bad) = native_agents(&config.agent_files);
    warnings.extend(bad);
    let native = NativeDriver::new(NativeDriverConfig::new(
        providers,
        catalog.clone(),
        state_dir.to_path_buf(),
        agents,
    ));
    reg(&mut registry, Arc::new(native))?;

    if mock {
        reg(&mut registry, Arc::new(MockDriver::new()))?;
    }

    Ok(Drivers {
        registry,
        hosts: vec![ext, claude],
        rule_enforcing: vec![DriverKind::from(NATIVE_KIND)], // lint:allow(driver-name)
        warnings,
        claude: bridge,
    })
}

/// The model registry from the `[providers.*]` tables.
fn providers(config: &LoadedConfig) -> Result<Registry, String> {
    let Some(table) = config.other.get("providers") else {
        return Ok(Registry::new());
    };
    let parsed: BTreeMap<String, ProviderConfig> = table
        .clone()
        .try_into()
        .map_err(|e: toml::de::Error| format!("[providers]: {}", e.message()))?;
    Registry::from_config(&parsed).map_err(|e| format!("[providers]: {e}"))
}

/// The native agent definitions: every agent file whose driver is the
/// native one, as the native loop reads them (for its `task` tool).
pub fn native_agents(files: &[AgentFile]) -> (Vec<ac_agent::AgentDefinition>, Vec<String>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for f in files {
        if f.driver.as_deref() != Some(NATIVE_KIND) {
            // lint:allow(driver-name)
            continue;
        }
        match native_definition(f) {
            Ok(d) => out.push(d),
            Err(e) => bad.push(format!("{}: {e}", f.path.display())),
        }
    }
    (out, bad)
}

fn native_definition(f: &AgentFile) -> Result<ac_agent::AgentDefinition, String> {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(f.id.clone()));
    if let Some(d) = &f.description {
        m.insert("description".into(), Value::String(d.clone()));
    }
    if let Some(v) = &f.config.model {
        m.insert("model".into(), Value::String(v.clone()));
    }
    if let Some(v) = &f.config.effort {
        m.insert("effort".into(), Value::String(v.clone()));
    }
    if let Some(v) = &f.config.permission_mode {
        m.insert(
            "permission_mode".into(),
            Value::String(v.as_str().to_owned()),
        );
    }
    for key in ["mode", "permissions"] {
        if let Some(v) = f.settings.get(key) {
            m.insert(key.into(), v.clone());
        }
    }
    if !f.mcp_servers.is_empty() {
        let names: Vec<Value> = f
            .mcp_servers
            .iter()
            .filter_map(|s| s.name().map(|n| Value::String(n.to_owned())))
            .collect();
        m.insert("mcp".into(), Value::Array(names));
    }
    m.insert(
        "prompt".into(),
        Value::String(f.prompt.clone().unwrap_or_default()),
    );
    serde_json::from_value(Value::Object(m)).map_err(|e| e.to_string())
}
