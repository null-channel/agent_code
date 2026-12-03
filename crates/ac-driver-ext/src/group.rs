//! A driver process's process group.
//!
//! A driver starts children of its own (the Claude Code process under the
//! Claude bridge, shells, MCP servers), and they inherit its stdout. The
//! driver is started as the leader of a new process group, and stopping it
//! stops the whole group: `SIGTERM` first, then `SIGKILL` for whatever is
//! left after [`STOP_GRACE`]. A [`Group`] dropped before it was stopped (its
//! supervisor task was dropped with the runtime) kills the group at once.

use std::time::Duration;

use tokio::process::Child;
use tokio::time::Instant;

/// How long the group has between `SIGTERM` and `SIGKILL`.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(2);

/// How often a stopping group is checked for survivors.
const POLL: Duration = Duration::from_millis(20);

/// The process group led by a driver process.
pub(crate) struct Group {
    #[cfg(unix)]
    pgid: Option<nix::unistd::Pid>,
    armed: bool,
}

impl Group {
    /// The group led by the process `pid` (started with `process_group(0)`).
    pub(crate) fn new(pid: Option<u32>) -> Self {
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
    /// [`STOP_GRACE`]; reaps the leader. Returns once nothing of the group
    /// is left (or the kill was sent).
    pub(crate) async fn stop(&mut self, child: &mut Child) {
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
