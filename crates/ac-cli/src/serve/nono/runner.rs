//! Both private commands are modes of the running server executable. Stdio
//! belongs to the agent protocol, so launch data travels separately. The
//! supervisor retains the proxy and scratch directory for exactly one child.
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Command;

use ac_server::sandbox::{Launch, Restrictions};
use serde::de::DeserializeOwned;

use super::proxy;
use crate::error::{CliError, CliResult};

pub(super) const PLAN: &str = "_AGENTCODE_SANDBOX_PLAN";

fn plan<T: DeserializeOwned>() -> CliResult<T> {
    std::env::var(PLAN)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or_else(|| CliError::new("missing or invalid private sandbox plan"))
}

pub(crate) fn worker(command: Vec<OsString>) -> CliResult {
    let launch: Launch = plan()?;
    let mut prepared = launch.prepare().map_err(|e| CliError::new(e.to_string()))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| CliError::new("cannot start sandbox supervisor"))?;
    let scratch = tempfile::Builder::new()
        .prefix("agentcode-sandbox-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| CliError::new("cannot create sandbox scratch directory"))?;
    let program =
        std::env::current_exe().map_err(|_| CliError::new("cannot locate sandbox executable"))?;
    let mut child = Command::new(program);
    child
        .arg("sandbox-exec")
        .arg("--")
        .args(command)
        .env_clear()
        .envs(prepared.environment)
        .env(
            "TMPDIR",
            scratch
                .path()
                .canonicalize()
                .map_err(|_| CliError::new("cannot locate sandbox scratch directory"))?,
        );

    // Run the proxy in this trusted supervisor, never in the sandboxed agent.
    if !prepared.network.credentials.is_empty()
        || !prepared.network.allow_domain.is_empty()
        || !prepared.network.deny_domain.is_empty()
    {
        let handle = proxy::start(
            &runtime,
            prepared.network,
            &prepared.endpoints,
            prepared.secrets,
        )?;
        prepared.restrictions.proxy_port = Some(handle.port);
        child.envs(&handle.environment);
    }
    let data = serde_json::to_string(&prepared.restrictions)
        .map_err(|_| CliError::new("cannot encode sandbox restrictions"))?;
    // Keep the existing process group so driver shutdown and grant expiry
    // terminate the proxy, exec child and its descendants together.
    child.env(PLAN, data);
    runtime.block_on(supervise(child.into()))
}

async fn supervise(mut command: tokio::process::Command) -> CliResult {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())
        .map_err(|_| CliError::new("cannot watch sandbox termination"))?;
    let mut child = command
        .spawn()
        .map_err(|_| CliError::new("could not start sandbox exec process"))?;
    // The driver signals the whole process group. Return through the normal
    // shutdown path so the temporary directory is removed on expiry as well.
    let status = tokio::select! {
        status = child.wait() => status.map_err(|_| CliError::new("sandbox process wait failed"))?,
        _ = term.recv() => return Err(CliError::with_code("", 143)),
    };
    if status.success() {
        Ok(())
    } else {
        let code = status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1));
        Err(CliError::with_code("", u8::try_from(code).unwrap_or(1)))
    }
}

pub(crate) fn exec(command: Vec<OsString>) -> CliResult {
    let restrictions: Restrictions = plan()?;
    let (program, args) = command
        .split_first()
        .ok_or_else(|| CliError::new("missing sandbox command"))?;
    let mut agent = Command::new(program);
    agent.args(args).env_remove(PLAN);
    restrictions
        .enforce(&std::env::temp_dir())
        .map_err(|e| CliError::new(e.to_string()))?;
    let error = agent.exec();
    Err(CliError::new(format!(
        "sandboxed command could not start ({})",
        error.kind()
    )))
}
