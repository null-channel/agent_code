//! [`ExtDriver`]: the [`Driver`] for out-of-process drivers, with a pool of
//! driver processes keyed by [`LaunchSpec`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender};
use ac_protocol::driver::methods::names;
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverOpenParams, DriverOpenResult, DriverProbeParams,
    DriverSessionParams, OpenParams, ProbeReport, ReadyEvent,
};
use async_trait::async_trait;
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot};

use crate::options::{ExtDriverOptions, LaunchSpec};
use crate::process::{DriverProcess, StartError};
use crate::route::{RouteMsg, SessionState, spawn_forwarder};
use crate::session::ExtSession;

/// One pool entry: the live process for a spec, if any. The async lock
/// makes concurrent opens for one spec share a single start.
type Slot = Arc<AsyncMutex<Option<Arc<DriverProcess>>>>;

type CommandBuilder = dyn Fn(&LaunchSpec) -> Result<Command, DriverError> + Send + Sync;

/// Runs agents whose driver is a separate program speaking the stdio driver
/// protocol (agents.md section 6).
///
/// The program comes from the agent's settings (`command`, with `env` added
/// to the server's environment), or from
/// [`ExtDriverOptions::default_command`]. One process serves every session
/// whose settings name the same command and environment. A process that
/// crashes, hangs or breaks the protocol ends each of its sessions with one
/// `fatal`; the next `open` starts a fresh process.
pub struct ExtDriver {
    opts: Arc<ExtDriverOptions>,
    command_builder: Option<Box<CommandBuilder>>,
    preamble: Option<Vec<u8>>,
    deadline: Option<tokio::time::Instant>,
    pool: Mutex<HashMap<LaunchSpec, Slot>>,
}

impl std::fmt::Debug for ExtDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtDriver")
            .field("kind", &self.opts.kind)
            .finish_non_exhaustive()
    }
}

impl Default for ExtDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtDriver {
    /// A host with the default options (kind `ext`, no default command).
    pub fn new() -> Self {
        Self::with_options(ExtDriverOptions::default())
    }

    /// A host with the given options.
    pub fn with_options(opts: ExtDriverOptions) -> Self {
        Self {
            opts: Arc::new(opts),
            command_builder: None,
            preamble: None,
            deadline: None,
            pool: Mutex::new(HashMap::new()),
        }
    }

    /// Hard lifetime for supervised processes with expiring permissions.
    pub fn with_deadline(mut self, deadline: Option<tokio::time::Instant>) -> Self {
        self.deadline = deadline;
        self
    }

    /// Private startup input for a bundled worker with a fixed launcher.
    /// This precedes the JSON-RPC handshake and stays out of agent settings,
    /// the command line, pool keys, and logs.
    pub fn with_preamble(mut self, bytes: Vec<u8>) -> Self {
        self.preamble = Some(bytes);
        self
    }

    /// Delegate command resolution and environment setup to a supervisor.
    /// The workspace is always part of the pool key in this mode, including
    /// for absolute commands. The callback must resolve the program itself.
    pub fn with_command_builder(
        mut self,
        build: impl Fn(&LaunchSpec) -> Result<Command, DriverError> + Send + Sync + 'static,
    ) -> Self {
        self.command_builder = Some(Box::new(build));
        self
    }

    fn launch_spec(
        &self,
        settings: &serde_json::Map<String, serde_json::Value>,
        cwd: Option<&str>,
    ) -> Result<LaunchSpec, DriverError> {
        let mut spec = LaunchSpec::from_settings(settings, self.opts.default_command.as_deref())?;
        if self.command_builder.is_some() {
            spec.cwd = cwd.map(str::to_owned);
            return Ok(spec);
        }
        match cwd {
            Some(cwd) => spec.for_dir(cwd),
            None => spec.on_path(),
        }
    }

    async fn start(&self, spec: &LaunchSpec) -> Result<Arc<DriverProcess>, StartError> {
        let cmd = match &self.command_builder {
            Some(build) => build(spec).map_err(StartError::NotStarted)?,
            None => {
                let mut cmd = Command::new(&spec.program);
                if let Some(cwd) = &spec.cwd {
                    cmd.current_dir(cwd);
                }
                cmd.args(&spec.args).envs(&spec.env);
                cmd
            }
        };
        DriverProcess::start(
            spec,
            self.opts.clone(),
            cmd,
            self.preamble.as_deref(),
            self.deadline,
        )
        .await
    }

    /// The options in use.
    pub fn options(&self) -> &ExtDriverOptions {
        &self.opts
    }

    fn pool(&self) -> MutexGuard<'_, HashMap<LaunchSpec, Slot>> {
        // A poisoned lock only means a panic elsewhere; the map is plain.
        self.pool.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn slot(&self, spec: &LaunchSpec) -> Slot {
        self.pool().entry(spec.clone()).or_default().clone()
    }

    /// The live process for `spec`, starting one when there is none or the
    /// last one died.
    async fn process(&self, spec: &LaunchSpec) -> Result<Arc<DriverProcess>, DriverError> {
        let slot = self.slot(spec);
        let mut guard = slot.lock().await;
        if let Some(p) = guard.as_ref()
            && p.shared.usable()
        {
            return Ok(p.clone());
        }
        *guard = None;
        let p = self.start(spec).await?;
        *guard = Some(p.clone());
        Ok(p)
    }

    /// The live process for `spec`, without starting one.
    async fn existing(&self, spec: &LaunchSpec) -> Option<Arc<DriverProcess>> {
        let slot = self.pool().get(spec).cloned()?;
        let guard = slot.lock().await;
        guard.as_ref().filter(|p| p.shared.usable()).cloned()
    }

    /// The number of driver processes currently running and accepting
    /// sessions.
    pub fn running_processes(&self) -> usize {
        self.pool()
            .values()
            .filter(|slot| {
                slot.try_lock()
                    .map(|g| g.as_ref().is_some_and(|p| p.shared.usable()))
                    // Locked: a start is in progress; count it.
                    .unwrap_or(true)
            })
            .count()
    }

    /// Shuts every driver process down: `driver/shutdown`, then a kill
    /// after the grace period. Live sessions get `fatal`. Later opens start
    /// new processes.
    pub async fn shutdown(&self) {
        let slots: Vec<Slot> = self.pool().drain().map(|(_, s)| s).collect();
        let mut stopping = Vec::new();
        for slot in slots {
            if let Some(p) = slot.lock().await.take() {
                stopping.push(p);
            }
        }
        let tasks: Vec<_> = stopping
            .into_iter()
            .map(|p| tokio::spawn(async move { p.shared.shutdown().await }))
            .collect();
        for t in tasks {
            let _ = t.await;
        }
    }

    /// Start a private process for one session. Closing the session also
    /// performs the shutdown handshake with the worker and its supervisor.
    pub async fn open_dedicated(
        &self,
        params: OpenParams,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        let spec = self.launch_spec(&params.agent_settings, Some(&params.cwd))?;
        let process = self.start(&spec).await?;
        match self.open_on(process.clone(), params, events).await {
            Ok(Some(mut session)) => {
                session.dedicated = true;
                Ok(Box::new(session))
            }
            Ok(None) => Err(DriverError::Crashed {
                message: "worker exited before opening a session".into(),
            }),
            Err(error) => {
                process.shared.shutdown().await;
                Err(error)
            }
        }
    }

    async fn open_on(
        &self,
        process: Arc<DriverProcess>,
        params: OpenParams,
        events: EventSender,
    ) -> Result<Option<ExtSession>, DriverError> {
        let session_id = uuid::Uuid::now_v7().to_string();
        let (route, route_rx) = mpsc::unbounded_channel();
        if process.shared.register(&session_id, route.clone()).is_err() {
            return Ok(None);
        }
        let state = Arc::new(SessionState::default());
        spawn_forwarder(session_id.clone(), route_rx, events, state.clone());
        // If this future is dropped before the session is handed out (the
        // server timed the open out), the guard unregisters the route,
        // silences the forwarder and asks the driver to close the session,
        // so nothing outlives the abandoned open.
        let mut guard = OpenGuard {
            process: &process,
            session_id: &session_id,
            state: &state,
            close: true,
            armed: true,
        };
        let open = DriverOpenParams {
            session_id: session_id.clone(),
            open: params,
        };
        let r: Result<DriverOpenResult, _> = process
            .shared
            .call(names::SESSION_OPEN, &open, self.opts.open_timeout)
            .await;
        let result = match r {
            Ok(r) => r,
            Err(e) => {
                // The guard unregisters the route; dropping it ends the
                // forwarder, and what it held is discarded, so a failed
                // open sends nothing. The driver has no session to close.
                guard.close = false;
                return Err(e);
            }
        };
        state.set_caps(result.capabilities);
        let (ack, done) = oneshot::channel();
        let ready = Box::new(ReadyEvent {
            resume_token: result.resume_token,
            config: result.config,
            capabilities: None,
        });
        if route.send(RouteMsg::Opened { ready, ack }).is_ok() {
            let _ = done.await;
        }
        guard.armed = false;
        drop(guard);
        Ok(Some(ExtSession::new(session_id, process, route, state)))
    }
}

#[async_trait]
impl Driver for ExtDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            kind: self.opts.kind.clone(),
            name: self.opts.name.clone(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// Probes through the driver program, passing `params` (with its `cwd`)
    /// through unchanged. With a `cwd`, the program is resolved for that
    /// directory ([`LaunchSpec::for_dir`]), and a relative one starts
    /// there. A program that could not be found or started is not
    /// installed; one that started and then failed (exited, hung, broke the
    /// protocol, refused the handshake or the probe) is failing: installed,
    /// with the reason and nothing learned.
    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        let spec = self.launch_spec(&params.agent_settings, params.cwd.as_deref());
        let spec = match spec {
            Ok(s) => s,
            Err(e) => return not_installed(e),
        };
        // Reuse a running process; otherwise start one just for the probe
        // and stop it again, so a probe leaves nothing running.
        let (process, temporary) = match self.existing(&spec).await {
            Some(p) => (p, false),
            None => match self.start(&spec).await {
                Ok(p) => (p, true),
                Err(StartError::NotStarted(e)) => return not_installed(e),
                Err(StartError::Failed(e)) => return failing(e),
            },
        };
        let r: Result<ProbeReport, _> = process
            .shared
            .call(names::DRIVER_PROBE, params, self.opts.probe_timeout)
            .await;
        if temporary {
            process.shared.shutdown().await;
        }
        r.unwrap_or_else(failing)
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        // CONTRACT: the stdio driver protocol (version 1) has no
        // driver-to-host calls, so out-of-process drivers cannot use the
        // host's file and terminal services yet.
        let _ = host;
        // Resolved for the session's directory, as a probe given that
        // directory resolves it.
        let spec = self.launch_spec(&params.agent_settings, Some(&params.cwd))?;
        // A process found usable can start retiring (idle shutdown) before
        // the session registers; then start a fresh one and try once more.
        for _ in 0..2 {
            let process = self.process(&spec).await?;
            if let Some(s) = self
                .open_on(process, params.clone(), events.clone())
                .await?
            {
                return Ok(Box::new(s));
            }
        }
        Err(DriverError::Crashed {
            message: "driver process stopped while the session was opening".to_owned(),
        })
    }
}

/// Cleans up a session whose open did not hand out an [`ExtSession`]:
/// the open failed, or its future was dropped part way.
struct OpenGuard<'a> {
    process: &'a DriverProcess,
    session_id: &'a str,
    state: &'a SessionState,
    /// Ask the driver to close the session (it may exist driver-side).
    close: bool,
    /// Cleared once the session is handed out.
    armed: bool,
}

impl Drop for OpenGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.state.abandon();
        self.process.shared.unregister(self.session_id);
        if self.close {
            self.process.shared.call_detached(
                names::SESSION_CLOSE,
                &DriverSessionParams {
                    session_id: self.session_id.to_owned(),
                },
            );
        }
    }
}

/// The program could not be found or started (or the settings name none).
fn not_installed(e: DriverError) -> ProbeReport {
    ProbeReport {
        installed: false,
        message: Some(e.to_string()),
        ..ProbeReport::default()
    }
}

/// The program started, then failed: the shape the server shows as an
/// error (installed, a message, no sign-in state, no capabilities).
fn failing(e: DriverError) -> ProbeReport {
    ProbeReport {
        installed: true,
        message: Some(e.to_string()),
        ..ProbeReport::default()
    }
}
