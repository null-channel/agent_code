//! Replacing a local server that an older program left running.
//!
//! The local server is detached: it outlives the app, so after an update
//! the app would go on talking to the server the previous version started,
//! and nothing the new version's server can do would work. The first time
//! the app connects to the local server it therefore asks its own
//! `agentcode` program to stop that server when it was built before the
//! program and nothing is going on in it (`agentcode stop --if-older
//! --if-idle`, see `crates/ac-cli/src/commands/stop.rs`); the connect that
//! follows starts the new one. A server with a turn running or a request
//! waiting is left alone, and the page is told ([`OlderServer::outdated`])
//! so the person can restart it when it suits them
//! ([`OlderServer::restart`]).
//!
//! It is asked once per run of the app. Nothing here stops a process
//! itself: the program does, and only the one listening on the socket.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

/// How long the program may take: it waits up to 30 seconds for a server to
/// stop.
const STOP_TIMEOUT: Duration = Duration::from_secs(45);

/// What `agentcode stop --json` printed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StopOutcome {
    /// `stopped`, `not_running`, `current`, `unknown` or `busy`.
    pub state: String,
    /// Sessions with a turn running or a request waiting.
    #[serde(default)]
    pub busy: usize,
}

/// Asks for an older local server to be stopped.
pub trait Stopper: Send + Sync + 'static {
    /// Stops the local server when it is older than the app's program;
    /// with `only_idle`, only when nothing is going on in it.
    fn stop_older(&self, only_idle: bool) -> BoxFuture<'static, Result<StopOutcome, String>>;
}

/// Runs `agentcode stop --if-older` for the socket.
pub struct BinaryStopper {
    pub binary: Option<PathBuf>,
    pub socket: PathBuf,
}

impl Stopper for BinaryStopper {
    fn stop_older(&self, only_idle: bool) -> BoxFuture<'static, Result<StopOutcome, String>> {
        let binary = self.binary.clone();
        let socket = self.socket.clone();
        Box::pin(async move {
            let Some(binary) = binary else {
                return Err("the agentcode program was not found".to_owned());
            };
            let mut cmd = tokio::process::Command::new(&binary);
            cmd.arg("stop")
                .arg("--json")
                .arg("--no-start")
                .arg("--if-older")
                .arg("--socket")
                .arg(&socket)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if only_idle {
                cmd.arg("--if-idle");
            }
            let out = tokio::time::timeout(STOP_TIMEOUT, cmd.output())
                .await
                .map_err(|_| {
                    format!(
                        "{} stop did not finish within {}s",
                        binary.display(),
                        STOP_TIMEOUT.as_secs()
                    )
                })?
                .map_err(|e| format!("cannot run {}: {e}", binary.display()))?;
            if !out.status.success() {
                let said = String::from_utf8_lossy(&out.stderr);
                return Err(format!("{} stop failed: {}", binary.display(), said.trim()));
            }
            serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("{} stop printed something else: {e}", binary.display()))
        })
    }
}

/// The local server is older than the app's program and was left running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Outdated {
    /// Sessions with a turn running or a request waiting, which a restart
    /// interrupts.
    pub busy: usize,
}

/// What the app knows about an older local server, and how to replace it.
pub struct OlderServer {
    stopper: Arc<dyn Stopper>,
    /// True once the server was looked at in this run of the app.
    checked: tokio::sync::Mutex<bool>,
    outdated: Mutex<Option<Outdated>>,
}

impl std::fmt::Debug for OlderServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OlderServer")
            .field("outdated", &self.outdated())
            .finish_non_exhaustive()
    }
}

impl OlderServer {
    pub fn new(stopper: Arc<dyn Stopper>) -> Self {
        Self {
            stopper,
            checked: tokio::sync::Mutex::new(false),
            outdated: Mutex::new(None),
        }
    }

    /// The first call stops an older server with nothing going on in it and
    /// remembers one that was left running; later calls do nothing. Callers
    /// arriving meanwhile wait for the first. A failure is logged and never
    /// keeps the app from connecting.
    pub async fn replace_once(&self) {
        let mut checked = self.checked.lock().await;
        if *checked {
            return;
        }
        *checked = true;
        match self.stopper.stop_older(true).await {
            Ok(outcome) => {
                if outcome.state == "stopped" {
                    tracing::info!("stopped the local server an older version left running");
                }
                self.set((outcome.state == "busy").then_some(Outdated { busy: outcome.busy }));
            }
            Err(e) => tracing::info!(error = %e, "could not look for an older local server"),
        }
    }

    /// The older server left running, if there is one.
    pub fn outdated(&self) -> Option<Outdated> {
        *self.outdated.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stops the older server whatever is going on in it; the page's next
    /// connect starts the new one. Returns what is left to say: `None` once
    /// no older server runs.
    pub async fn restart(&self) -> Result<Option<Outdated>, String> {
        let outcome = self.stopper.stop_older(false).await?;
        // `busy` cannot come back without `--if-idle`; anything else means
        // no older server is running any more.
        self.set(None);
        tracing::info!(state = %outcome.state, "restart of the older local server asked for");
        Ok(self.outdated())
    }

    fn set(&self, value: Option<Outdated>) {
        *self.outdated.lock().unwrap_or_else(PoisonError::into_inner) = value;
    }
}

#[cfg(test)]
mod tests;
