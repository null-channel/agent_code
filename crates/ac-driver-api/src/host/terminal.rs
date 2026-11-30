//! Real child processes behind [`super::LocalHost`] terminals.

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::{Notify, watch};

use super::{HostError, TerminalExit, TerminalOutput, TerminalSpec};

/// How long to wait for the output pipes to close after the command exited
/// (a background grandchild may hold them open).
const DRAIN_GRACE: Duration = Duration::from_secs(1);

/// One running or finished command.
pub(super) struct Terminal {
    buffer: Arc<Mutex<Buffer>>,
    exit: watch::Receiver<Option<TerminalExit>>,
    kill: Arc<Notify>,
}

#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    truncated: bool,
    limit: Option<usize>,
}

impl Buffer {
    fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
        if let Some(limit) = self.limit
            && self.bytes.len() > limit
        {
            let mut cut = self.bytes.len() - limit;
            // Never start in the middle of a UTF-8 sequence.
            while cut < self.bytes.len() && (self.bytes[cut] & 0b1100_0000) == 0b1000_0000 {
                cut += 1;
            }
            self.bytes.drain(..cut);
            self.truncated = true;
        }
    }
}

impl Terminal {
    /// Starts the command in `cwd`.
    pub(super) fn spawn(spec: &TerminalSpec, cwd: &Path) -> Result<Self, HostError> {
        let mut cmd = Command::new(&spec.command);
        cmd.args(&spec.args)
            .envs(&spec.env)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| HostError::Io {
            message: format!("cannot start `{}`: {e}", spec.command),
        })?;
        let buffer = Arc::new(Mutex::new(Buffer {
            limit: spec
                .output_byte_limit
                .map(|l| usize::try_from(l).unwrap_or(usize::MAX)),
            ..Buffer::default()
        }));
        let readers = [
            child.stdout.take().map(|s| spawn_reader(s, buffer.clone())),
            child.stderr.take().map(|s| spawn_reader(s, buffer.clone())),
        ];
        let (exit_tx, exit) = watch::channel(None);
        let kill = Arc::new(Notify::new());
        let kill_signal = kill.clone();
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                () = kill_signal.notified() => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            for reader in readers.into_iter().flatten() {
                let _ = tokio::time::timeout(DRAIN_GRACE, reader).await;
            }
            let _ = exit_tx.send(Some(exit_status(status)));
        });
        Ok(Self { buffer, exit, kill })
    }

    /// Output so far and the exit status if known.
    pub(super) fn output(&self) -> TerminalOutput {
        let buf = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
        TerminalOutput {
            output: String::from_utf8_lossy(&buf.bytes).into_owned(),
            truncated: buf.truncated,
            exit: self.exit.borrow().clone(),
        }
    }

    /// A receiver that yields the exit status once known.
    pub(super) fn exit_receiver(&self) -> watch::Receiver<Option<TerminalExit>> {
        self.exit.clone()
    }

    /// Asks the process to be killed. No effect once it exited.
    pub(super) fn kill(&self) {
        self.kill.notify_one();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Waits for the exit status on a receiver from [`Terminal::exit_receiver`].
pub(super) async fn wait_exit(
    mut rx: watch::Receiver<Option<TerminalExit>>,
) -> Result<TerminalExit, HostError> {
    match rx.wait_for(Option::is_some).await {
        Ok(v) => Ok(v.clone().unwrap_or_default()),
        Err(_) => Err(HostError::Io {
            message: "terminal supervisor stopped without an exit status".to_owned(),
        }),
    }
}

fn spawn_reader<R>(mut stream: R, buffer: Arc<Mutex<Buffer>>) -> tokio::task::JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut chunk = vec![0u8; 8192];
        loop {
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buffer
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(&chunk[..n]),
            }
        }
    })
}

fn exit_status(status: std::io::Result<std::process::ExitStatus>) -> TerminalExit {
    let Ok(status) = status else {
        return TerminalExit::default();
    };
    TerminalExit {
        exit_code: status.code(),
        signal: signal_name(&status),
    }
}

#[cfg(unix)]
fn signal_name(status: &std::process::ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    status.signal().map(|n| {
        match n {
            1 => "SIGHUP",
            2 => "SIGINT",
            3 => "SIGQUIT",
            6 => "SIGABRT",
            9 => "SIGKILL",
            11 => "SIGSEGV",
            13 => "SIGPIPE",
            15 => "SIGTERM",
            _ => return format!("SIG{n}"),
        }
        .to_owned()
    })
}

#[cfg(not(unix))]
fn signal_name(_status: &std::process::ExitStatus) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::Buffer;

    #[test]
    fn truncation_keeps_the_tail_on_a_char_boundary() {
        let mut b = Buffer {
            limit: Some(4),
            ..Buffer::default()
        };
        b.push("abé€".as_bytes()); // a b (2 bytes) (3 bytes) = 7 bytes
        assert!(b.truncated);
        assert_eq!(String::from_utf8(b.bytes).unwrap(), "€");
    }
}
