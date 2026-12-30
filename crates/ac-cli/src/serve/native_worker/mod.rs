//! Nullius is a single-session stdio driver. Only the daemon selects the
//! executable and bootstrap. Neither is taken from an agent's command line.
mod providers;
mod stdio;

use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use ac_agent::{AgentDefinition, NATIVE_KIND, NativeDriver, NativeDriverConfig};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender};
use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_llm::Catalog;
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverProbeParams, OpenParams, ProbeReport,
};
use ac_server::config::nono::access::{Kind, SESSION};
use ac_server::local_models::ProviderConfigs;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::process::Command;

use super::nono::Supervisor;
pub(crate) use stdio::run;

pub(super) const PROJECT: &str = "_agentcode_project";

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Definitions {
    pub agents: Vec<AgentDefinition>,
    pub protected: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct Bootstrap {
    catalog: Catalog,
    state_dir: PathBuf,
    definitions: Definitions,
    providers: providers::Providers,
    request_access: bool,
}

fn invalid(message: &str) -> DriverError {
    DriverError::InvalidParams {
        message: message.into(),
    }
}

fn driver(boot: Bootstrap) -> Result<NativeDriver, DriverError> {
    let mut config = NativeDriverConfig::new(
        boot.providers.build()?,
        boot.catalog,
        boot.state_dir,
        boot.definitions.agents,
    );
    config.request_access = boot.request_access;
    config.protected_dirs.extend(boot.definitions.protected);
    Ok(NativeDriver::new(config))
}

pub(super) struct Worker {
    pub catalog: Catalog,
    pub state_dir: PathBuf,
    pub definitions: Definitions,
    pub providers: Arc<RwLock<ProviderConfigs>>,
    pub supervisor: Option<Arc<Supervisor>>,
}

fn descriptor() -> DriverDescriptor {
    DriverDescriptor {
        kind: NATIVE_KIND.into(),
        name: "Nullius".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

pub(super) fn executable() -> Result<PathBuf, DriverError> {
    let path =
        std::env::current_exe().map_err(|_| invalid("cannot locate the agentcode executable"))?;
    // Cargo runs unit tests in a harness under the profile directory.
    // Use the actual CLI built for the integration targets.
    #[cfg(test)]
    let path = path
        .ancestors()
        .find(|p| {
            matches!(
                p.file_name().and_then(|s| s.to_str()),
                Some("build" | "deps")
            )
        })
        .and_then(|p| p.parent())
        .ok_or_else(|| invalid("missing Cargo output directory"))?
        .join("agentcode");
    Ok(path)
}

impl Worker {
    fn host(&self, settings: &mut Map<String, Value>) -> Result<ExtDriver, DriverError> {
        if ["command", "env"].iter().any(|k| settings.contains_key(*k)) {
            return Err(invalid(
                "Nullius does not accept command, environment or worker overrides",
            ));
        }
        let mut definitions = self.definitions.clone();
        if let Some(supervisor) = &self.supervisor {
            if let Some(project) = settings.remove(PROJECT) {
                definitions = serde_json::from_value(project)
                    .map_err(|_| invalid("invalid project definitions"))?;
            }
            if let Some(ids) = &supervisor.policy.agents {
                definitions.agents.retain(|agent| ids.contains(&agent.id));
            }
        }
        let sid = settings
            .remove(SESSION)
            .and_then(|s| serde_json::from_value(s).ok());
        let access = self.supervisor.as_ref().and_then(|s| s.access.as_ref());
        let grants = access.map(|a| a.snapshot(sid.as_ref())).unwrap_or_default();
        let services = self.supervisor.as_ref().map(|s| {
            let mut names = s.policy.credentials.clone();
            names.extend(s.policy.vault_services().map(str::to_owned));
            names.extend(
                grants
                    .resources
                    .iter()
                    .filter(|g| g.kind == Kind::Credential)
                    .map(|g| g.resource.clone()),
            );
            names
        });
        let providers = providers::Providers::select(
            &self
                .providers
                .read()
                .unwrap_or_else(PoisonError::into_inner),
            services.as_deref(),
            settings.get("provider").and_then(Value::as_str),
        );
        let boot = Bootstrap {
            request_access: sid.is_some() && access.is_some(),
            state_dir: self.state_dir.clone(),
            catalog: self.catalog.clone(),
            definitions,
            providers,
        };
        let preamble = ac_protocol::framing::encode_line(&boot)
            .map_err(|_| invalid("could not encode Nullius configuration"))?;

        let program = executable()?;
        let supervisor = self.supervisor.clone();
        let state = self.state_dir.clone();
        let opts = ExtDriverOptions {
            kind: NATIVE_KIND.into(),
            name: descriptor().name,
            idle_timeout: None,
            default_command: Some(vec!["agentcode".into(), "native-worker".into()]),
            ..Default::default()
        };
        // A fresh host for each call prevents pooling across workspaces.
        Ok(ExtDriver::with_options(opts)
            .with_preamble(preamble)
            .with_deadline(grants.deadline)
            .with_command_builder(move |spec| {
                if let Some(supervisor) = &supervisor {
                    return supervisor.worker(spec.cwd.as_deref(), &program, &state, &grants);
                }
                let mut cmd = Command::new(&program);
                cmd.arg("native-worker");
                Ok(cmd)
            }))
    }
}

#[async_trait]
impl Driver for Worker {
    fn descriptor(&self) -> DriverDescriptor {
        descriptor()
    }
    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        let mut params = params.clone();
        params.agent_settings.remove(SESSION);
        match self.host(&mut params.agent_settings) {
            Ok(host) => host.probe(&params).await,
            Err(e) => ProbeReport {
                message: Some(e.to_string()),
                ..Default::default()
            },
        }
    }
    async fn open(
        &self,
        mut params: OpenParams,
        _host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        self.host(&mut params.agent_settings)?
            .open_dedicated(params, events)
            .await
    }
}

#[cfg(test)]
mod tests;
