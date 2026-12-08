//! How a machine's server is reached: a [`MachineConnector`] opens a fresh
//! [`MachineTransport`] for every attempt. The server's own is
//! [`SshConnector`], which runs `ssh -T -o BatchMode=yes -- <host> <command>
//! connect --stdio` (the program is `$AGENTCODE_SSH` when set). Tests
//! replace it with one that joins in-process servers
//! ([`crate::testing::MemoryMachines`]).

use std::ffi::OsString;
use std::io::Read;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ac_protocol::Message;
use ac_protocol::model::SshTarget;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use futures::{FutureExt, Sink, SinkExt, Stream, StreamExt, TryStreamExt};
use tokio::sync::watch;

/// Any error a transport reports.
pub type TransportError = Box<dyn std::error::Error + Send + Sync>;

/// The environment variable that replaces `ssh` (tests point it at a
/// script).
pub const SSH_ENV: &str = "AGENTCODE_SSH";

/// The remote program when the target names none.
pub const DEFAULT_COMMAND: &str = "agentcode";

/// How much of the child's stderr is kept.
const STDERR_KEEP: usize = 4096;
/// How long to wait for the child's stderr to end once its connection did.
const STDERR_GRACE: Duration = Duration::from_millis(500);

/// One connection to a machine's server: a stream of messages from it and
/// a sink for messages to it, and what its process printed, when there is
/// one.
pub struct MachineTransport {
    pub(crate) incoming: BoxStream<'static, Result<Message, TransportError>>,
    pub(crate) outgoing: Pin<Box<dyn Sink<Message, Error = TransportError> + Send>>,
    pub(crate) stderr: Option<StderrTail>,
}

impl std::fmt::Debug for MachineTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MachineTransport")
    }
}

impl MachineTransport {
    /// A transport that is both a stream and a sink of messages (for
    /// example one end of `ac_client::memory::pair`).
    pub fn new<T, E>(transport: T) -> Self
    where
        T: Stream<Item = Result<Message, E>> + Sink<Message, Error = E> + Send + 'static,
        E: Into<TransportError> + 'static,
    {
        let (sink, stream) = transport.split();
        Self {
            incoming: stream.map_err(Into::into).boxed(),
            outgoing: Box::pin(sink.sink_map_err(Into::into)),
            stderr: None,
        }
    }

    /// A transport from separate read and write halves.
    pub fn from_parts<St, Si, E1, E2>(stream: St, sink: Si) -> Self
    where
        St: Stream<Item = Result<Message, E1>> + Send + 'static,
        Si: Sink<Message, Error = E2> + Send + 'static,
        E1: Into<TransportError> + 'static,
        E2: Into<TransportError> + 'static,
    {
        Self {
            incoming: stream.map_err(Into::into).boxed(),
            outgoing: Box::pin(sink.sink_map_err(Into::into)),
            stderr: None,
        }
    }
}

/// Opens connections to machines. Called once per attempt.
pub trait MachineConnector: Send + Sync + 'static {
    /// Opens a connection to the server at `target`. The error is a
    /// sentence for the machine's `detail`.
    fn connect(&self, target: &SshTarget) -> BoxFuture<'static, Result<MachineTransport, String>>;
}

/// The end of what a child process wrote to its stderr.
#[derive(Clone)]
pub(crate) struct StderrTail {
    text: Arc<Mutex<Vec<u8>>>,
    done: watch::Receiver<bool>,
}

impl StderrTail {
    /// Reads `reader` to its end on the blocking pool, keeping the end.
    fn spawn(mut reader: std::io::PipeReader) -> Self {
        let text = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done) = watch::channel(false);
        let keep = text.clone();
        tokio::task::spawn_blocking(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut t = keep.lock().unwrap_or_else(PoisonError::into_inner);
                t.extend_from_slice(buf.get(..n).unwrap_or_default());
                if t.len() > STDERR_KEEP {
                    let cut = t.len() - STDERR_KEEP;
                    t.drain(..cut);
                }
            }
            let _ = done_tx.send(true);
        });
        Self { text, done }
    }

    /// The last lines written, once the writer is done or a moment has
    /// passed. `None` when nothing was written.
    pub(crate) async fn last_lines(&self) -> Option<String> {
        let mut done = self.done.clone();
        let _ = tokio::time::timeout(STDERR_GRACE, done.wait_for(|d| *d)).await;
        let bytes = self
            .text
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        last_lines(&String::from_utf8_lossy(&bytes))
    }
}

/// The last few non-empty lines of `text`, joined, at most 500 characters.
pub(crate) fn last_lines(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(3);
    let joined = lines.get(start..).unwrap_or_default().join(" ");
    if joined.is_empty() {
        return None;
    }
    let chars: Vec<char> = joined.chars().collect();
    let from = chars.len().saturating_sub(500);
    Some(chars.get(from..).unwrap_or_default().iter().collect())
}

/// The SSH program: `$AGENTCODE_SSH`, else `ssh` from `PATH`.
pub(crate) fn ssh_program() -> OsString {
    std::env::var_os(SSH_ENV)
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| OsString::from("ssh"))
}

/// `<program> -T -o BatchMode=yes -- <host> <command> connect --stdio`.
/// `BatchMode` makes a password or host-key question fail instead of
/// waiting for a terminal nobody has; `--` keeps the host from being read
/// as an option (it is validated not to begin with `-` as well).
pub(crate) fn ssh_args(target: &SshTarget) -> Vec<String> {
    let command = target
        .command
        .clone()
        .unwrap_or_else(|| DEFAULT_COMMAND.to_owned());
    vec![
        "-T".to_owned(),
        "-o".to_owned(),
        "BatchMode=yes".to_owned(),
        "--".to_owned(),
        target.host.clone(),
        command,
        "connect".to_owned(),
        "--stdio".to_owned(),
    ]
}

/// The connector the server uses: SSH, with the child in a process group
/// of its own that is stopped as a whole when the connection ends.
#[derive(Debug, Default, Clone)]
pub struct SshConnector {
    program: Option<OsString>,
}

impl SshConnector {
    /// Runs `program` instead of `ssh` (or `$AGENTCODE_SSH`), with the same
    /// arguments.
    pub fn with_program(program: impl Into<OsString>) -> Self {
        Self {
            program: Some(program.into()),
        }
    }
}

impl MachineConnector for SshConnector {
    fn connect(&self, target: &SshTarget) -> BoxFuture<'static, Result<MachineTransport, String>> {
        let args = ssh_args(target);
        let program = self.program.clone().unwrap_or_else(ssh_program);
        async move { spawn_ssh(program, args) }.boxed()
    }
}

fn spawn_ssh(program: OsString, args: Vec<String>) -> Result<MachineTransport, String> {
    let mut command = tokio::process::Command::new(&program);
    command.args(&args);
    let (reader, writer) =
        std::io::pipe().map_err(|e| format!("cannot make a pipe for ssh's errors: {e}"))?;
    command.stderr(writer);
    // `command` (holding the pipe's write end) is consumed: once the child
    // is spawned only the child holds it, so the reader sees its end.
    let conn = ac_net::connect_command(command).map_err(|e| e.to_string())?;
    let stderr = StderrTail::spawn(reader);
    let (_, reader, writer) = conn.split();
    let incoming = reader
        .filter_map(|item| async move {
            match item {
                Ok(m) => Some(Ok(m)),
                Err(e) if !e.is_fatal() => {
                    tracing::debug!(error = %e, "skipping an unreadable message from a machine");
                    None
                }
                Err(e) => Some(Err(TransportError::from(e.to_string()))),
            }
        })
        .boxed();
    Ok(MachineTransport {
        incoming,
        outgoing: Box::pin(writer.sink_map_err(|e| TransportError::from(e.to_string()))),
        stderr: Some(stderr),
    })
}

/// A connector that never connects: the default of test servers, so no
/// test runs `ssh` by accident.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoConnector;

impl MachineConnector for NoConnector {
    fn connect(&self, _: &SshTarget) -> BoxFuture<'static, Result<MachineTransport, String>> {
        async { Err("this server cannot reach other machines".to_owned()) }.boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_batch_mode_and_ends_options_before_the_host() {
        let t = SshTarget {
            host: "me@devbox".into(),
            command: None,
        };
        assert_eq!(
            ssh_args(&t),
            [
                "-T",
                "-o",
                "BatchMode=yes",
                "--",
                "me@devbox",
                "agentcode",
                "connect",
                "--stdio"
            ]
        );
        let t = SshTarget {
            host: "devbox".into(),
            command: Some("/opt/ac/bin/agentcode".into()),
        };
        assert_eq!(ssh_args(&t)[5], "/opt/ac/bin/agentcode");
    }

    #[test]
    fn the_end_of_stderr_becomes_the_detail() {
        assert_eq!(last_lines(""), None);
        assert_eq!(last_lines("\n  \n"), None);
        let t =
            "banner\nmore\nWarning: x\n\nssh: connect to host devbox port 22: Connection refused\n";
        assert_eq!(
            last_lines(t).as_deref(),
            Some("more Warning: x ssh: connect to host devbox port 22: Connection refused")
        );
        let long = "x".repeat(900);
        assert_eq!(last_lines(&long).map(|s| s.len()), Some(500));
    }
}
