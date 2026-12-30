//! Dedicated process drivers for a user's nono policies. The supervisor
//! command is built at spawn time, outside driver settings and RPC payloads.

mod proxy;
mod runner;
pub(crate) use runner::{exec, worker};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ac_driver_acp::{AcpDriver, AgentConnector, AgentHandle, AgentIo, Launch, ProcessConnector};
use ac_driver_api::DriverRegistry;
use ac_driver_codex::{CodexDriver, LaunchError, LaunchSpec, Launcher, Pipes, ProcessLauncher};
use ac_driver_ext::ExtDriver;
use ac_llm::Catalog;
use ac_protocol::ProjectId;
use ac_protocol::driver::DriverError;
use ac_server::config::nono::{
    Nono, Policy,
    access::{Access, Grants},
};
use async_trait::async_trait;
use tokio::process::Command;

use super::built::NeedsBuild;
use super::title_prices::codex_title_prices;
use crate::claude::ClaudeBridge;
use crate::error::{CliError, CliResult};

pub(super) struct Supervisor {
    project_id: ProjectId,
    binary: PathBuf,
    pub(super) policy: Policy,
    pub(super) access: Option<Arc<Access>>,
}

impl Supervisor {
    fn command(
        &self,
        cwd: Option<&str>,
        program: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
    ) -> Result<Command, DriverError> {
        let grants = self
            .access
            .as_ref()
            .map(|a| a.snapshot(None))
            .unwrap_or_default();
        let mut cmd = self.supervise(cwd, env, &grants, None)?;
        cmd.arg("--").arg(program).args(args);
        Ok(cmd)
    }

    pub(super) fn worker(
        &self,
        cwd: Option<&str>,
        program: &Path,
        state: &Path,
        grants: &Grants,
    ) -> Result<Command, DriverError> {
        let bad = || DriverError::InvalidParams {
            message: "cannot prepare private Nullius sandbox state".into(),
        };
        if !state.is_absolute() {
            return Err(bad());
        }
        crate::paths::create_private_dir(state).map_err(|_| bad())?;
        if state.canonicalize().map_err(|_| bad())? != state {
            return Err(bad());
        }
        let mut cmd = self.supervise(cwd, &BTreeMap::new(), grants, Some(state))?;
        cmd.arg("--").arg(program).arg("native-worker");
        Ok(cmd)
    }

    fn supervise(
        &self,
        cwd: Option<&str>,
        env: &BTreeMap<String, String>,
        grants: &Grants,
        state: Option<&Path>,
    ) -> Result<Command, DriverError> {
        let invalid = |message: &str| DriverError::InvalidParams {
            message: message.into(),
        };
        let cwd = cwd
            .filter(|s| Path::new(s).is_absolute())
            .ok_or_else(|| invalid("nono requires an absolute workspace directory"))?;
        // In particular, never apply a project's PATH, HOME or dynamic
        // loader settings to the unsandboxed supervisor.
        if !env.is_empty() {
            return Err(invalid(
                "nono requires an agent without env or home overrides. Set non-sensitive variables in the nono profile instead",
            ));
        }
        let mut cmd = Command::new(&self.binary);
        cmd.env_clear().current_dir(cwd);
        for key in [
            "HOME",
            "LANG",
            "USER",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(std::env::split_paths(&path).filter(|p| p.is_absolute()))
            .map_err(|_| invalid("invalid server PATH for nono"))?;
        if path.is_empty() {
            return Err(invalid(
                "nono requires an absolute directory on the server PATH",
            ));
        }
        cmd.env("PATH", path);
        let plan = ac_server::sandbox::Launch {
            project_id: Some(self.project_id.clone()),
            policy: self.policy.clone(),
            grants: grants.resources.clone(),
            state: state.map(Path::to_owned),
        };
        let encoded = serde_json::to_string(&plan).map_err(|_| invalid("invalid sandbox plan"))?;
        cmd.arg("sandbox-worker").env(runner::PLAN, encoded);
        Ok(cmd)
    }
}

#[async_trait]
impl Launcher for Supervisor {
    async fn launch(&self, spec: &LaunchSpec) -> Result<Pipes, LaunchError> {
        let failed = |message| LaunchError::Failed {
            program: self.binary.display().to_string(),
            message,
        };
        let cmd = self
            .command(spec.cwd.as_deref(), &spec.program, &spec.args, &spec.env)
            .map_err(|e| failed(e.to_string()))?;
        // A missing supervisor is not a missing app-server.
        ProcessLauncher::launch_command(cmd).map_err(|e| failed(e.to_string()))
    }
}

impl AgentConnector for Supervisor {
    fn connect(&self, launch: &Launch) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError> {
        let (program, args) =
            launch
                .settings
                .command
                .split_first()
                .ok_or_else(|| DriverError::InvalidParams {
                    message: "missing sandboxed command".into(),
                })?;
        ProcessConnector::connect_command(self.command(
            Some(&launch.cwd),
            program,
            args,
            &launch.settings.env,
        )?)
    }
}

/// Each project has its own process pools. Only drivers with a launch
/// boundary are registered, even if more drivers are added to the server.
pub(super) fn registries(
    config: &Nono,
    catalog: &Catalog,
    bridge: &ClaudeBridge,
    hosts: &mut Vec<Arc<ExtDriver>>,
    native: &super::project_native::NativeForProjects,
    executable: &Path,
) -> CliResult<BTreeMap<ProjectId, DriverRegistry>> {
    let mut registries = BTreeMap::new();
    for (id, policy) in &config.projects {
        let supervisor = Arc::new(Supervisor {
            project_id: id.clone(),
            binary: executable.to_owned(),
            policy: policy.clone(),
            access: native.access.get(id).cloned(),
        });
        let mut registry = DriverRegistry::new();
        let mut add = |driver: Arc<dyn ac_driver_api::Driver>| {
            registry
                .register(driver)
                .map_err(|e| CliError::new(e.to_string()))
        };
        add(Arc::new(
            CodexDriver::with_launcher(supervisor.clone())
                .with_title_prices(codex_title_prices(catalog)),
        ))?;
        add(Arc::new(
            AcpDriver::with_connector(supervisor.clone()).without_host_services(),
        ))?;
        if !id
            .as_str()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(CliError::new("invalid nono project ID for Nullius state"));
        }
        add(native.restricted(id, supervisor.clone()))?;
        let mut host = |opts| {
            let supervisor = supervisor.clone();
            let driver = Arc::new(ExtDriver::with_options(opts).with_command_builder(
                move |spec| {
                    supervisor.command(spec.cwd.as_deref(), &spec.program, &spec.args, &spec.env)
                },
            ));
            hosts.push(driver.clone());
            driver
        };
        add(host(Default::default()))?;
        add(Arc::new(NeedsBuild::new(
            host(super::registry::bridge_options(bridge)),
            bridge.clone(),
        )))?;
        registries.insert(id.clone(), registry);
    }
    Ok(registries)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod access_tests;
