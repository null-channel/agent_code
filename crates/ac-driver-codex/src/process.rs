//! Running the app-server in a process group of its own, watching it exit,
//! and stopping the whole group.
//!
//! The app-server starts children of its own (shells, MCP servers), and they
//! inherit its stdout. So:
//!
//! - it is started as the leader of a new process group, and stopping it
//!   stops the group: `SIGTERM` first, `SIGKILL` for whatever is left after
//!   [`STOP_GRACE`];
//! - its stdout is relayed through a pipe of our own that ends shortly after
//!   the app-server exits, even while a grandchild still holds the real one,
//!   so a dead app-server is always noticed;
//! - when the app-server exits by itself, the rest of its group is stopped
//!   too.
//!
//! [`Control`] stops the group when asked or dropped. If the runtime goes
//! away first, the supervisor task is dropped and kills the group on its
//! way out.

use std::io;
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

/// How long the group has between `SIGTERM` and `SIGKILL`.
pub const STOP_GRACE: Duration = Duration::from_secs(2);

/// After the app-server exits, how long what is still in its stdout is
/// read before the relay ends.
const DRAIN: Duration = Duration::from_millis(250);

/// How often a stopping group is checked for survivors.
const POLL: Duration = Duration::from_millis(20);

/// The relay pipe's buffer.
const RELAY_BUFFER: usize = 64 * 1024;

/// A started app-server.
pub(crate) struct Spawned {
    /// Its stdin.
    pub stdin: ChildStdin,
    /// Its stdout, relayed: ends shortly after it exits.
    pub stdout: DuplexStream,
    /// Its stderr.
    pub stderr: Option<ChildStderr>,
    /// Stops the group; dropping it does too.
    pub control: Control,
}

/// Stops the app-server's process group when [`Control::stop`] is called
/// or when dropped.
pub(crate) struct Control {
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

impl Control {
    /// Starts stopping the group (politely, then forcibly). Idempotent;
    /// returns at once.
    pub fn stop(&self) {
        let tx = self
            .stop
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts `cmd` with piped stdio as the leader of a new process group, and
/// the tasks that relay its stdout and supervise it. Needs a Tokio runtime.
pub(crate) fn spawn(mut cmd: Command) -> io::Result<Spawned> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    // From here on, an early return drops the group guard, which kills it.
    let group = Group::new(child.id());
    let missing = |what: &str| io::Error::other(format!("no {what} pipe"));
    let stdin = child.stdin.take().ok_or_else(|| missing("stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| missing("stdout"))?;
    let stderr = child.stderr.take();
    let (exited_tx, exited_rx) = watch::channel(false);
    let (stop_tx, stop_rx) = oneshot::channel();
    let (relay_in, relay_out) = tokio::io::duplex(RELAY_BUFFER);
    tokio::spawn(relay(stdout, relay_in, exited_rx));
    tokio::spawn(supervise(child, group, stop_rx, exited_tx));
    Ok(Spawned {
        stdin,
        stdout: relay_out,
        stderr,
        control: Control {
            stop: Mutex::new(Some(stop_tx)),
        },
    })
}

/// Waits for the app-server to exit or to be told to stop, then stops the
/// whole group.
async fn supervise(
    mut child: Child,
    mut group: Group,
    mut stop: oneshot::Receiver<()>,
    exited: watch::Sender<bool>,
) {
    tokio::select! {
        status = child.wait() => {
            tracing::debug!(
                target: "ac_driver_codex::process",
                "the app-server exited ({})",
                status.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string())
            );
            let _ = exited.send(true);
        }
        // Asked to stop, or the control was dropped.
        _ = &mut stop => {}
    }
    group.stop(&mut child).await;
    let _ = exited.send(true);
}

/// Copies the app-server's stdout into the relay pipe until it ends, or
/// until [`DRAIN`] after the app-server exited.
async fn relay(mut from: ChildStdout, mut to: DuplexStream, mut exited: watch::Receiver<bool>) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut deadline: Option<Instant> = None;
    loop {
        let read = match deadline {
            Some(d) => match tokio::time::timeout_at(d, from.read(&mut buf)).await {
                Ok(r) => r,
                Err(_) => break,
            },
            None => tokio::select! {
                r = from.read(&mut buf) => r,
                // Exited, or the supervisor is gone: drain, then end.
                _ = exited.wait_for(|e| *e) => {
                    deadline = Some(Instant::now() + DRAIN);
                    continue;
                }
            },
        };
        match read {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
        }
    }
    // Dropping `to` ends the relayed stream.
}

/// The app-server's process group. Dropped while armed (the supervisor
/// task was dropped part way), it kills the group.
struct Group {
    #[cfg(unix)]
    pgid: Option<nix::unistd::Pid>,
    armed: bool,
}

impl Group {
    fn new(pid: Option<u32>) -> Self {
        #[cfg(not(unix))]
        let _ = pid;
        Self {
            #[cfg(unix)]
            pgid: pid
                .and_then(|p| i32::try_from(p).ok())
                .map(nix::unistd::Pid::from_raw),
            armed: true,
        }
    }

    /// `SIGTERM` to the group, then `SIGKILL` to whatever is left after
    /// [`STOP_GRACE`]; reaps the leader.
    async fn stop(&mut self, child: &mut Child) {
        self.terminate(child);
        let deadline = Instant::now() + STOP_GRACE;
        while self.alive(child) {
            if Instant::now() >= deadline {
                self.kill(child);
                break;
            }
            // Reaps the leader as soon as it exits.
            let _ = tokio::time::timeout(POLL, child.wait()).await;
        }
        let _ = child.wait().await;
        self.armed = false;
    }

    #[cfg(unix)]
    fn terminate(&self, child: &mut Child) {
        use nix::sys::signal::{Signal, killpg};
        match self.pgid {
            // ESRCH means the group is already gone.
            Some(pgid) => {
                let _ = killpg(pgid, Signal::SIGTERM);
            }
            None => {
                let _ = child.start_kill();
            }
        }
    }

    #[cfg(not(unix))]
    fn terminate(&self, child: &mut Child) {
        let _ = child.start_kill();
    }

    #[cfg(unix)]
    fn kill(&self, child: &mut Child) {
        use nix::sys::signal::{Signal, killpg};
        if let Some(pgid) = self.pgid {
            let _ = killpg(pgid, Signal::SIGKILL);
        }
        let _ = child.start_kill();
    }

    #[cfg(not(unix))]
    fn kill(&self, child: &mut Child) {
        let _ = child.start_kill();
    }

    /// True while any process of the group (the leader included, until
    /// reaped) exists.
    #[cfg(unix)]
    fn alive(&self, child: &mut Child) -> bool {
        match self.pgid {
            Some(pgid) => nix::sys::signal::killpg(pgid, None).is_ok(),
            None => matches!(child.try_wait(), Ok(None)),
        }
    }

    #[cfg(not(unix))]
    fn alive(&self, child: &mut Child) -> bool {
        matches!(child.try_wait(), Ok(None))
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.armed
            && let Some(pgid) = self.pgid
        {
            let _ = nix::sys::signal::killpg(pgid, nix::sys::signal::Signal::SIGKILL);
        }
    }
}
