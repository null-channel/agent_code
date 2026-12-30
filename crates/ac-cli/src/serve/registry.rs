//! Assembling the driver registry. This is the one place driver kinds are
//! named: each built-in driver is registered here, and the server and
//! everything else find drivers by the kind configuration gives. It also
//! decides which agents are built in. The native agent can take its
//! model from the prompt instead of a saved default.

use std::path::Path;
use std::sync::Arc;

use ac_agent::NATIVE_KIND;
use ac_driver_acp::AcpDriver;
use ac_driver_api::{DriverRegistry, MOCK_KIND, MockDriver};
use ac_driver_codex::CodexDriver;
use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_llm::{Catalog, Registry};
use ac_protocol::DriverKind;
use ac_server::config::{AgentFile, DefaultAgent, LoadedConfig};
use serde_json::{Map, Value};

use super::built::NeedsBuild;
use super::project_native::NativeForProjects;
use super::title_prices::codex_title_prices;
use crate::claude::{self, ClaudeBridge};
use crate::error::{CliError, CliResult};

/// The kind the Claude bridge is registered under.
pub const CLAUDE_KIND: &str = "claude"; // lint:allow(driver-name)

/// The assembled drivers, plus handles the server needs at shutdown.
pub struct Drivers {
    /// The registry for the server.
    pub registry: DriverRegistry,
    /// Process drivers for the projects with a nono policy.
    pub nono_drivers: std::collections::BTreeMap<ac_protocol::ProjectId, DriverRegistry>,
    /// Out-of-process hosts, shut down when the server stops.
    pub hosts: Vec<Arc<ExtDriver>>,
    /// Driver kinds that enforce an agent file's permission rules.
    pub rule_enforcing: Vec<DriverKind>,
    pub question_drivers: Vec<DriverKind>,
    /// The driver kinds that get a built-in default agent: those that work
    /// with no configuration.
    pub default_agents: Vec<DefaultAgent>,
    /// Warnings about configuration that did not apply.
    pub warnings: Vec<String>,
    /// How the Claude driver is run.
    pub claude: ClaudeBridge,
    /// Native drivers built for trusted projects that define native
    /// agents, with their subagent definitions.
    pub project_drivers: Arc<NativeForProjects>,
}

pub(super) fn bridge_options(bridge: &ClaudeBridge) -> ExtDriverOptions {
    ExtDriverOptions {
        kind: DriverKind::from(CLAUDE_KIND), // lint:allow(driver-name)
        name: "Claude".to_owned(),
        default_command: Some(bridge.command()),
        ..ExtDriverOptions::default()
    }
}

/// Builds every built-in driver, and the mock driver when asked.
pub fn assemble(
    config: &LoadedConfig,
    catalog: &Catalog,
    state_dir: &Path,
    mock: bool,
) -> CliResult<Drivers> {
    assemble_with_executable(
        config,
        catalog,
        state_dir,
        mock,
        super::native_worker::executable,
    )
}

pub(super) fn assemble_with_executable(
    config: &LoadedConfig,
    catalog: &Catalog,
    state_dir: &Path,
    mock: bool,
    executable: impl FnOnce() -> Result<std::path::PathBuf, ac_protocol::driver::DriverError>,
) -> CliResult<Drivers> {
    let mut warnings = Vec::new();
    let mut registry = DriverRegistry::new();
    let reg = |r: &mut DriverRegistry, d: Arc<dyn ac_driver_api::Driver>| {
        r.register(d).map_err(|e| CliError::new(e.to_string()))
    };

    // Agents that work with no configuration get a default agent; ACP and
    // `ext` need a command, so they get none.
    let mut defaults = Vec::new();

    let codex: Arc<dyn ac_driver_api::Driver> =
        Arc::new(CodexDriver::new().with_title_prices(codex_title_prices(catalog)));
    defaults.push(DefaultAgent::new(codex.descriptor().kind.0));
    reg(&mut registry, codex)?;
    reg(&mut registry, Arc::new(AcpDriver::new()))?;

    let ext = Arc::new(ExtDriver::new());
    reg(&mut registry, ext.clone())?;

    let bridge = claude::locate(&config.other);
    let claude = Arc::new(ExtDriver::with_options(bridge_options(&bridge)));
    reg(
        &mut registry,
        Arc::new(NeedsBuild::new(claude.clone(), bridge.clone())),
    )?;
    defaults.push(DefaultAgent::new(CLAUDE_KIND)); // lint:allow(driver-name)

    let configs = ac_server::local_models::provider_configs(config, &mut warnings);
    let providers = ac_server::local_models::registry(&configs, &mut warnings);
    let default = native_default(config, &providers).unwrap_or_else(|warning| {
        warnings.push(warning);
        None
    });
    defaults.push(default.unwrap_or_else(|| {
        // The prompt picks the provider. Avoid additional model requests
        // and cross-provider delegation unless configured explicitly.
        let mut settings = Map::new();
        settings.insert("titles".into(), Value::Bool(false));
        settings.insert("subagents".into(), Value::Array(Vec::new()));
        DefaultAgent::new(NATIVE_KIND).with_settings(settings)
    }));
    let (agents, bad) = native_agents(&config.agent_files);
    warnings.extend(bad);
    let mut project_drivers =
        NativeForProjects::new(configs, catalog.clone(), state_dir.to_path_buf(), agents);
    for id in config.nono.projects.keys() {
        let access = ac_server::config::nono::access::Access::load(&config.paths, id)
            .map_err(CliError::new)?;
        project_drivers.access.insert(id.clone(), Arc::new(access));
    }
    let project_drivers = Arc::new(project_drivers);
    reg(&mut registry, project_drivers.global())?;

    if mock {
        reg(&mut registry, Arc::new(MockDriver::new()))?;
        defaults.push(DefaultAgent::new(MOCK_KIND));
    }

    let mut hosts = vec![ext, claude];
    let nono_drivers = if config.nono.projects.is_empty() {
        Default::default()
    } else {
        let exe = executable().map_err(|e| CliError::new(e.to_string()))?;
        super::nono::registries(
            &config.nono,
            catalog,
            &bridge,
            &mut hosts,
            &project_drivers,
            &exe,
        )?
    };
    Ok(Drivers {
        registry,
        hosts,
        nono_drivers,
        question_drivers: vec![DriverKind::from(NATIVE_KIND), DriverKind::from(CLAUDE_KIND)],
        rule_enforcing: vec![DriverKind::from(NATIVE_KIND)], // lint:allow(driver-name)
        default_agents: defaults,
        warnings,
        claude: bridge,
        project_drivers,
    })
}

/// Preserve an explicit default when its provider resolves.
fn native_default(
    config: &LoadedConfig,
    providers: &Registry,
) -> Result<Option<DefaultAgent>, String> {
    let model = config
        .other
        .get("drivers")
        .and_then(toml::Value::as_table)
        .and_then(|d| d.get(NATIVE_KIND)) // the driver's own config table
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("model"));
    let Some(model) = model else {
        return Ok(None);
    };
    let Some(model) = model.as_str().filter(|m| !m.trim().is_empty()) else {
        return Err(format!(
            "[drivers.{NATIVE_KIND}] model: expected a model id"
        ));
    };
    if providers.names().next().is_none() {
        return Err(format!(
            "[drivers.{NATIVE_KIND}] model is set but no [providers] are configured. \
             Choose a model at prompt time instead"
        ));
    }
    providers
        .resolve(model)
        .map_err(|e| format!("[drivers.{NATIVE_KIND}] model `{model}`: {e}"))?;
    let mut settings = Map::new();
    settings.insert("model".into(), Value::String(model.to_owned()));
    Ok(Some(DefaultAgent::new(NATIVE_KIND).with_settings(settings)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use ac_driver_api::Driver;
    use ac_server::config::ConfigPaths;

    fn config(toml_text: &str) -> LoadedConfig {
        let mut c = LoadedConfig::defaults(ConfigPaths {
            config_dir: "/nonexistent/config".into(),
            data_dir: "/nonexistent/data".into(),
        });
        c.other = toml::from_str(toml_text).unwrap();
        c
    }

    fn kinds(d: &Drivers) -> Vec<&str> {
        d.default_agents.iter().map(|a| a.kind.as_str()).collect()
    }

    const PROVIDER: &str =
        "[providers.local]\nkind = \"openai_compatible\"\nbase_url = \"http://127.0.0.1:9/v1\"\n";

    #[test]
    fn prompt_model_is_available_without_a_default() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::bundled().unwrap();
        let d = assemble(&config(""), &catalog, dir.path(), false).unwrap();
        let codex = CodexDriver::new().descriptor().kind;
        assert_eq!(kinds(&d), vec![codex.as_str(), CLAUDE_KIND, NATIVE_KIND]);
        // Every kind is still registered, for configuration to use.
        assert_eq!(d.registry.kinds().count(), 5);

        let d = assemble(&config(""), &catalog, dir.path(), true).unwrap();
        assert_eq!(kinds(&d).last(), Some(&MOCK_KIND));

        // An explicit model is still the default.
        let with_model = format!("{PROVIDER}\n[drivers.native]\nmodel = \"local/m\"\n");
        let d = assemble(&config(&with_model), &catalog, dir.path(), false).unwrap();
        let native = d.default_agents.last().unwrap();
        assert_eq!(native.kind.as_str(), NATIVE_KIND);
        assert_eq!(native.settings["model"], "local/m");
        let agents = ac_server::config::default_agents(&d.registry, &d.default_agents);
        let native = agents
            .iter()
            .find(|a| a.id.as_str() == NATIVE_KIND)
            .unwrap();
        assert_eq!(native.name, "Nullius");
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);

        let d = assemble(&config(PROVIDER), &catalog, dir.path(), false).unwrap();
        assert!(kinds(&d).contains(&NATIVE_KIND));
        assert!(
            !d.default_agents
                .last()
                .unwrap()
                .settings
                .contains_key("model")
        );
        let no_provider = "[drivers.native]\nmodel = \"local/m\"\n";
        let d = assemble(&config(no_provider), &catalog, dir.path(), false).unwrap();
        assert!(kinds(&d).contains(&NATIVE_KIND));
        assert!(
            !d.default_agents
                .last()
                .unwrap()
                .settings
                .contains_key("model")
        );
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        let unknown = format!("{PROVIDER}\n[drivers.native]\nmodel = \"other/m\"\n");
        let d = assemble(&config(&unknown), &catalog, dir.path(), false).unwrap();
        assert!(kinds(&d).contains(&NATIVE_KIND));
        assert!(
            !d.default_agents
                .last()
                .unwrap()
                .settings
                .contains_key("model")
        );
        assert!(d.warnings[0].contains("other/m"), "{:?}", d.warnings);
    }
}
