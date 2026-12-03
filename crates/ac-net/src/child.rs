//! The child-process transport: line-framed JSON-RPC over a child's stdin
//! and stdout. The SSH transport is this with
//! `ssh -T -- <host> agentcode connect --stdio` (see [`ssh_command`]).

use std::ffi::OsStr;
use std::io;
use std::pin::Pin;
use std::process::{ExitStatus, Stdio};
use std::task::{Context, Poll};
use std::time::Duration;

use futures::StreamExt;
use tokio::io::AsyncWrite;
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::connection::{Connection, MessageStream};
use crate::error::{ConnectError, RecvError};
use crate::line::{DropOnShutdown, line_sink, line_stream};
use crate::peer::PeerInfo;

/// How long to wait for the child to exit after its stdout closes before
/// the stream ends without an exit status.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// How long output still in the pipe may take to arrive after the child
/// has exited, before the stream ends anyway (something outside the process
/// group still holds the pipe open).
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// How long the child has to exit after its stdin is closed before its
/// process group is stopped.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

type Item = Result<ac_protocol::Message, RecvError>;
type ExitResult = io::Result<ExitStatus>;

/// Spawns `command` and speaks line-framed JSON-RPC over its stdin and
/// stdout.
///
/// stdin and stdout are replaced with pipes; stderr is left as configured
/// (inherited by default, so `ssh` can print its errors). The child runs in
/// a process group of its own, and the whole group is stopped (SIGKILL):
///
/// - when the child exits, so helpers it left behind (an ssh control
///   master, a background job) do not outlive it;
/// - when the connection's reading half is dropped;
/// - when the sending half has been closed or dropped (which closes the
///   child's stdin) and the child has not exited within five seconds.
///
/// The stream ends promptly when the child exits, even if something still
/// holds its stdout open: output already in the pipe is still delivered
/// (for up to half a second), then an unsuccessful exit becomes a final
/// [`RecvError::ChildExited`].
///
/// Because the child is not in the terminal's foreground process group, it
/// cannot read from the terminal: a command that prompts there (an ssh
/// password prompt) stops instead. Use key or agent authentication.
pub fn connect_command(mut command: Command) -> Result<Connection, ConnectError> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let mut child = command
        .spawn()
        .map_err(|source| ConnectError::Spawn { program, source })?;
    // The child leads its own group, so its pid is the group id.
    let group = ProcessGroup::new(child.id());
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(ConnectError::Io(io::Error::other(
            "child process has no piped stdin or stdout",
        )));
    };
    let stop = CancellationToken::new();
    let stdin_closed = CancellationToken::new();
    let (exit_tx, exit_rx) = oneshot::channel();
    tokio::spawn(watch_child(
        child,
        group,
        stop.clone(),
        stdin_closed.clone(),
        exit_tx,
    ));
    let incoming = Incoming {
        lines: line_stream(stdout),
        exit: Some(exit_rx),
        status: None,
        drain_until: None,
        finished: false,
        _stop: stop.drop_guard(),
    };
    let stdin = ChildStdinWriter {
        inner: DropOnShutdown::new(stdin),
        closed: Some(stdin_closed.drop_guard()),
    };
    Ok(Connection::new(
        PeerInfo::child_process(),
        Box::pin(futures::stream::unfold(incoming, Incoming::next)),
        line_sink(stdin),
    ))
}

/// The child's process group, stopped once.
struct ProcessGroup {
    pgid: Option<nix::unistd::Pid>,
}

impl ProcessGroup {
    fn new(pid: Option<u32>) -> Self {
        let pgid = pid
            .and_then(|p| i32::try_from(p).ok())
            .map(nix::unistd::Pid::from_raw);
        Self { pgid }
    }

    /// Sends SIGKILL to the whole group. Later calls do nothing, so a group
    /// id reused after the group is gone is never signalled.
    fn kill(&mut self) {
        if let Some(pgid) = self.pgid.take() {
            // ESRCH means the group is already gone, which is fine.
            let _ = nix::sys::signal::killpg(pgid, nix::sys::signal::Signal::SIGKILL);
        }
    }
}

impl Drop for ProcessGroup {
    /// Covers the watcher task being dropped (runtime shutdown).
    fn drop(&mut self) {
        self.kill();
    }
}

/// Waits for the child to exit, stopping its group when asked to or when it
/// outlives a closed stdin, then stops whatever is left of the group and
/// reports the exit status.
async fn watch_child(
    mut child: Child,
    mut group: ProcessGroup,
    stop: CancellationToken,
    stdin_closed: CancellationToken,
    exit: oneshot::Sender<ExitResult>,
) {
    let status = tokio::select! {
        status = child.wait() => status,
        () = stop.cancelled() => {
            group.kill();
            child.wait().await
        }
        () = async {
            stdin_closed.cancelled().await;
            tokio::time::sleep(CLOSE_GRACE).await;
        } => {
            tracing::debug!("child did not exit after its stdin closed; stopping its group");
            group.kill();
            child.wait().await
        }
    };
    group.kill();
    let _ = exit.send(status);
}

/// The incoming side: lines from the child's stdout until they end or the
/// child has exited and the pipe is drained, then the exit status.
struct Incoming {
    lines: MessageStream,
    /// The exit status from the watcher, until it arrives.
    exit: Option<oneshot::Receiver<ExitResult>>,
    /// The exit status, once it arrived.
    status: Option<ExitResult>,
    /// After the child exited: when to stop waiting for more output.
    drain_until: Option<Instant>,
    finished: bool,
    /// Stops the process group when the reading half is dropped.
    _stop: DropGuard,
}

impl Incoming {
    async fn next(mut self) -> Option<(Item, Self)> {
        if self.finished {
            return None;
        }
        loop {
            tokio::select! {
                biased;
                item = self.lines.next() => match item {
                    Some(item) => return Some((item, self)),
                    None => break,
                },
                status = recv_exit(&mut self.exit), if self.exit.is_some() => {
                    self.exit = None;
                    self.status = status;
                    self.drain_until = Some(Instant::now() + DRAIN_GRACE);
                }
                () = sleep_until(self.drain_until), if self.drain_until.is_some() => break,
            }
        }
        self.finished = true;
        if let Some(exit) = self.exit.take() {
            // stdout closed first: give the child a moment to exit. If it
            // does not, it is stopped when this stream is dropped.
            self.status = tokio::time::timeout(EXIT_GRACE, exit)
                .await
                .ok()
                .and_then(Result::ok);
        }
        let item = match self.status.take()? {
            Ok(status) if status.success() => return None,
            Ok(status) => Err(RecvError::ChildExited(status)),
            Err(e) => Err(RecvError::Io(e)),
        };
        Some((item, self))
    }
}

/// The exit status, or `None` if the watcher is gone without one.
async fn recv_exit(exit: &mut Option<oneshot::Receiver<ExitResult>>) -> Option<ExitResult> {
    match exit {
        Some(rx) => rx.await.ok(),
        None => std::future::pending().await,
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// The child's stdin. Closing or dropping it starts the grace period after
/// which the process group is stopped.
struct ChildStdinWriter {
    inner: DropOnShutdown<ChildStdin>,
    /// Cancels its token when dropped: once stdin is closed.
    closed: Option<DropGuard>,
}

impl AsyncWrite for ChildStdinWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = std::task::ready!(Pin::new(&mut self.inner).poll_shutdown(cx));
        self.closed = None;
        Poll::Ready(result)
    }
}

/// The command for the SSH transport:
/// `ssh -T -- <host> agentcode connect --stdio`.
///
/// `--` keeps a host value that starts with `-` from being read as an ssh
/// option. `remote_program` is normally `agentcode`.
pub fn ssh_command(host: impl AsRef<OsStr>, remote_program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("ssh");
    command
        .arg("-T")
        .arg("--")
        .arg(host)
        .arg(remote_program)
        .args(["connect", "--stdio"]);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_command_shape() {
        let cmd = ssh_command("-oProxyCommand=evil", "agentcode");
        let std = cmd.as_std();
        assert_eq!(std.get_program(), "ssh");
        let args: Vec<_> = std
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "-T",
                "--",
                "-oProxyCommand=evil",
                "agentcode",
                "connect",
                "--stdio"
            ]
        );
    }
}
