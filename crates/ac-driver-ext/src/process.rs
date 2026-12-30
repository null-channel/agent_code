//! One driver process: spawning, the `driver/initialize` handshake, its
//! reader, writer and supervisor tasks, and graceful shutdown.
//!
//! [`DriverProcess`] is the handle sessions and the pool hold. The child is
//! the leader of a process group of its own; when the last handle is
//! dropped, the process dies, or the host gives up on it, the whole group is
//! stopped ([`crate::group`]). Calls and message dispatch live in
//! [`crate::rpc`].

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use ac_protocol::driver::methods::names;
use ac_protocol::driver::{
    DRIVER_PROTOCOL_VERSION, DriverAck, DriverDescriptor, DriverError, DriverEvent,
    DriverInitializeParams, DriverInitializeResult, DriverShutdownParams, FatalEvent,
};
use tokio::io::{AsyncRead, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Notify, mpsc, oneshot, watch};

use crate::group::Group;
use crate::lines::LineReader;
use crate::options::{ExtDriverOptions, LaunchSpec};
use crate::route::{RouteMsg, RouteTx};
use crate::rpc::Pending;

/// The longest stderr line logged as one line; longer ones are split.
const STDERR_LINE_BYTES: usize = 16 * 1024;

/// A handle on a running driver process. Dropping the last handle kills it.
pub(crate) struct DriverProcess {
    pub(crate) shared: Arc<Shared>,
    pub(crate) descriptor: DriverDescriptor,
    /// Dropped with the handle; the supervisor then kills the child.
    _guard: oneshot::Sender<()>,
}

/// State shared by the handle and the process's tasks.
pub(crate) struct Shared {
    pub(crate) label: String,
    pub(crate) pid: Option<u32>,
    pub(crate) opts: Arc<ExtDriverOptions>,
    pub(crate) out: mpsc::UnboundedSender<Vec<u8>>,
    state: Mutex<ProcState>,
    kill: Notify,
    exited: watch::Receiver<bool>,
}

#[derive(Default)]
pub(crate) struct ProcState {
    /// Why the process is dead; set once.
    pub(crate) dead: Option<String>,
    /// Shutting down: no new sessions.
    pub(crate) retiring: bool,
    pub(crate) next_id: i64,
    pub(crate) pending: HashMap<i64, Pending>,
    pub(crate) sessions: HashMap<String, RouteTx>,
    /// Bumped whenever the session count changes, so a stale idle timer
    /// does nothing.
    idle_epoch: u64,
}

/// Why a session could not be registered on a process.
#[derive(Debug)]
pub(crate) struct Retired;

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, ProcState> {
        // A poisoned lock only means a panic elsewhere; the data is plain.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The crashed error for calls on a dead process, if it is dead.
    pub(crate) fn dead(&self) -> Option<DriverError> {
        self.lock()
            .dead
            .as_ref()
            .map(|m| DriverError::Crashed { message: m.clone() })
    }

    /// True while the process can take new sessions.
    pub(crate) fn usable(&self) -> bool {
        let g = self.lock();
        g.dead.is_none() && !g.retiring
    }

    /// Marks the process dead (once): every pending call fails with
    /// `crashed`, every live session gets one `fatal`, and the child is
    /// killed.
    pub(crate) fn fail(&self, reason: String) {
        self.stop(reason, false);
    }

    fn stop(&self, reason: String, expired: bool) {
        let (pending, sessions, expected) = {
            let mut g = self.lock();
            if g.dead.is_some() {
                return;
            }
            g.dead = Some(reason.clone());
            (
                std::mem::take(&mut g.pending),
                std::mem::take(&mut g.sessions),
                g.retiring,
            )
        };
        if expired || (expected && sessions.is_empty()) {
            tracing::debug!(driver = %self.label, pid = ?self.pid, "driver process stopped: {reason}");
        } else {
            tracing::warn!(
                driver = %self.label,
                pid = ?self.pid,
                sessions = sessions.len(),
                "driver process failed: {reason}"
            );
        }
        for (_, p) in pending {
            let _ = p.send(Err(crate::rpc::CallError::Dead(reason.clone())));
        }
        for (_, route) in sessions {
            let event = if expired {
                RouteMsg::Event(Box::new(DriverEvent::Fatal(FatalEvent {
                    error: DriverError::Other {
                        code: "sandbox_access_expired".into(),
                        message: reason.clone(),
                    },
                })))
            } else {
                RouteMsg::Crashed(reason.clone())
            };
            let _ = route.send(event);
        }
        self.kill.notify_one();
    }

    /// Adds a session's route. Fails when the process is dead or retiring.
    pub(crate) fn register(&self, session_id: &str, route: RouteTx) -> Result<(), Retired> {
        let mut g = self.lock();
        if g.dead.is_some() || g.retiring {
            return Err(Retired);
        }
        g.sessions.insert(session_id.to_owned(), route);
        g.idle_epoch += 1;
        Ok(())
    }

    /// Removes a session's route; starts the idle timer when it was the
    /// last.
    pub(crate) fn unregister(self: &Arc<Self>, session_id: &str) {
        let epoch = {
            let mut g = self.lock();
            if g.sessions.remove(session_id).is_none() {
                return;
            }
            g.idle_epoch += 1;
            if !g.sessions.is_empty() || g.dead.is_some() || g.retiring {
                return;
            }
            g.idle_epoch
        };
        let Some(idle) = self.opts.idle_timeout else {
            return;
        };
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(self);
        rt.spawn(async move {
            tokio::time::sleep(idle).await;
            let Some(shared) = weak.upgrade() else {
                return;
            };
            {
                let mut g = shared.lock();
                if g.idle_epoch != epoch || g.dead.is_some() || g.retiring {
                    return;
                }
                g.retiring = true;
            }
            tracing::debug!(driver = %shared.label, "shutting down idle driver process");
            shared.shutdown().await;
        });
    }

    /// Waits up to `limit` for the child to have exited.
    pub(crate) async fn wait_exited(&self, limit: std::time::Duration) {
        let mut exited = self.exited.clone();
        let _ = tokio::time::timeout(limit, exited.wait_for(|e| *e)).await;
    }

    /// Asks the process to exit (`driver/shutdown`), waits the grace
    /// period, then kills it. Live sessions get `fatal`.
    pub(crate) async fn shutdown(&self) {
        self.lock().retiring = true;
        if self.dead().is_none() {
            let r: Result<DriverAck, _> = self
                .call(
                    names::DRIVER_SHUTDOWN,
                    &DriverShutdownParams {},
                    self.opts.request_timeout,
                )
                .await;
            if let Err(e) = r {
                tracing::debug!(driver = %self.label, "driver/shutdown failed: {e}");
            }
        }
        let mut exited = self.exited.clone();
        let wait = exited.wait_for(|e| *e);
        if tokio::time::timeout(self.opts.shutdown_grace, wait)
            .await
            .is_err()
        {
            tracing::debug!(driver = %self.label, "driver did not exit in time; killing it");
            self.fail("driver process was shut down".to_owned());
            self.kill.notify_one();
            let mut exited = self.exited.clone();
            let _ = exited.wait_for(|e| *e).await;
        }
        self.fail("driver process was shut down".to_owned());
    }
}

impl DriverProcess {
    /// Spawns the program (in `spec.cwd` when set) and runs
    /// `driver/initialize`.
    pub(crate) async fn start(
        spec: &LaunchSpec,
        opts: Arc<ExtDriverOptions>,
        mut cmd: Command,
        preamble: Option<&[u8]>,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<Arc<Self>, StartError> {
        if deadline.is_some_and(|t| t <= tokio::time::Instant::now()) {
            return Err(StartError::NotStarted(internal(
                "temporary sandbox access expired",
            )));
        }
        let label = spec.label();
        let program = cmd.as_std().get_program().to_string_lossy().into_owned();
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd
            .spawn()
            .map_err(|e| StartError::NotStarted(spawn_error(&program, &e)))?;
        let pid = child.id();
        // From here on, an early return drops the group, which kills it.
        let group = Group::new(pid);
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(StartError::NotStarted(internal(
                "driver process has no piped stdio",
            )));
        };
        tracing::info!(
            driver = %label,
            pid = ?pid,
            args = spec.args.len(),
            env_added = spec.env.len(),
            "started driver process"
        );

        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (exited_tx, exited_rx) = watch::channel(false);
        let (guard_tx, guard_rx) = oneshot::channel();
        let shared = Arc::new(Shared {
            label: label.clone(),
            pid,
            opts: opts.clone(),
            out: out_tx,
            state: Mutex::new(ProcState::default()),
            kill: Notify::new(),
            exited: exited_rx,
        });
        tokio::spawn(write_loop(stdin, out_rx, Arc::downgrade(&shared)));
        tokio::spawn(crate::rpc::read_loop(
            LineReader::new(stdout, opts.max_line_bytes),
            shared.clone(),
        ));
        tokio::spawn(stderr_loop(stderr, label.clone(), pid));
        tokio::spawn(supervise(
            child,
            group,
            shared.clone(),
            guard_rx,
            exited_tx,
            deadline,
        ));

        if let Some(bytes) = preamble {
            shared
                .out
                .send(bytes.to_vec())
                .map_err(|_| StartError::Failed(internal("driver closed during startup")))?;
        }
        let init = DriverInitializeParams {
            protocol: DRIVER_PROTOCOL_VERSION,
            host: opts.host.clone(),
        };
        let result: DriverInitializeResult = shared
            .call(names::DRIVER_INITIALIZE, &init, opts.initialize_timeout)
            .await
            .map_err(StartError::Failed)?;
        if result.protocol == 0 || result.protocol > DRIVER_PROTOCOL_VERSION {
            shared.fail("incompatible driver protocol version".to_owned());
            return Err(StartError::Failed(internal(&format!(
                "`{label}` speaks driver protocol version {}; this host speaks version {}",
                result.protocol, DRIVER_PROTOCOL_VERSION
            ))));
        }
        tracing::info!(
            driver = %label,
            pid = ?pid,
            kind = %result.driver.kind,
            name = %result.driver.name,
            version = %result.driver.version,
            protocol = result.protocol,
            "driver initialized"
        );
        Ok(Arc::new(Self {
            shared,
            descriptor: result.driver,
            _guard: guard_tx,
        }))
    }
}

/// Why [`DriverProcess::start`] failed.
#[derive(Debug)]
pub(crate) enum StartError {
    /// The program could not be found or started.
    NotStarted(DriverError),
    /// It started, then failed: it exited, did not answer
    /// `driver/initialize`, or speaks another protocol version.
    Failed(DriverError),
}

impl From<StartError> for DriverError {
    fn from(e: StartError) -> Self {
        match e {
            StartError::NotStarted(e) | StartError::Failed(e) => e,
        }
    }
}

fn spawn_error(program: &str, e: &std::io::Error) -> DriverError {
    match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
            DriverError::NotInstalled {
                message: format!("could not start driver program `{program}`: {e}"),
            }
        }
        _ => internal(&format!("could not start driver program `{program}`: {e}")),
    }
}

pub(crate) fn internal(message: &str) -> DriverError {
    DriverError::Other {
        code: "internal".to_owned(),
        message: message.to_owned(),
    }
}

async fn write_loop(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
    shared: Weak<Shared>,
) {
    while let Some(line) = rx.recv().await {
        let r = async {
            stdin.write_all(&line).await?;
            stdin.flush().await
        }
        .await;
        if let Err(e) = r {
            if let Some(s) = shared.upgrade() {
                s.fail(format!("could not write to the driver: {e}"));
            }
            return;
        }
    }
}

/// Logs the driver's stderr line by line. Never interpreted.
async fn stderr_loop<R: AsyncRead + Unpin>(stderr: R, label: String, pid: Option<u32>) {
    let mut reader = LineReader::new(stderr, STDERR_LINE_BYTES);
    let mut buf = Vec::new();
    loop {
        match reader.next_line(&mut buf).await {
            Ok(true) => {
                let text = String::from_utf8_lossy(&buf);
                let text = text.trim_end_matches(['\r', '\n']);
                tracing::info!(target: "ac_driver_ext::stderr", driver = %label, pid = ?pid, "{text}");
            }
            Ok(false) => return,
            Err(crate::lines::LineError::TooLong { .. }) => {
                tracing::info!(target: "ac_driver_ext::stderr", driver = %label, pid = ?pid, "(over-long stderr line skipped)");
            }
            Err(crate::lines::LineError::Io(_)) => return,
        }
    }
}

/// Waits for the child to exit, or for the host to give up on it (a
/// failure, the shutdown grace expiring, or the last handle dropped). Then
/// stops the whole process group: what the driver started is stopped with
/// it, even when the driver itself exited. `exited` is set once nothing of
/// the group is left.
async fn supervise(
    mut child: Child,
    mut group: Group,
    shared: Arc<Shared>,
    guard: oneshot::Receiver<()>,
    exited: watch::Sender<bool>,
    deadline: Option<tokio::time::Instant>,
) {
    tokio::select! {
        () = async {
            match deadline {
                Some(t) => tokio::time::sleep_until(t).await,
                None => std::future::pending().await,
            }
        } => {
            shared.stop("temporary sandbox access expired, resume to continue with current permissions".into(), true);
        }
        status = child.wait() => {
            let reason = match status {
                Ok(s) => format!("driver process exited ({s})"),
                Err(e) => format!("could not wait for the driver process: {e}"),
            };
            shared.fail(reason);
        }
        () = shared.kill.notified() => {}
        _ = guard => {
            shared.fail("driver process released".to_owned());
        }
    }
    group.stop(&mut child).await;
    let _ = exited.send(true);
}
