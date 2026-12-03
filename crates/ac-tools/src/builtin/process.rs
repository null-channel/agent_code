//! Running a shell command in its own process group, streaming its output,
//! with a timeout and cancellation that kill the whole group.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::shorten::{HeadTail, Shortened};

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// It exited by itself (possibly killed by a signal from elsewhere).
    Exited,
    /// It ran past the timeout and was killed.
    TimedOut,
    /// The call was cancelled and it was killed.
    Cancelled,
}

/// What a finished command produced.
#[derive(Debug)]
pub(super) struct RunOutput {
    /// Combined stdout and stderr, head and tail kept.
    pub output: Shortened,
    /// The exit code; `None` when killed by a signal.
    pub exit_code: Option<i32>,
    /// How it ended.
    pub end: End,
}

/// What to run.
pub(super) struct Spec<'a> {
    pub shell: &'a Path,
    pub command: &'a str,
    pub cwd: &'a Path,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

/// How long to wait for the pipes to close after the process group is gone.
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// Run `spec.command` with `spec.shell -c`, calling `on_output` with each
/// chunk of output as it arrives.
pub(super) async fn run(
    spec: Spec<'_>,
    cancel: CancellationToken,
    on_output: &(dyn Fn(&str) + Send + Sync),
) -> std::io::Result<RunOutput> {
    let mut cmd = Command::new(spec.shell);
    cmd.arg("-c")
        .arg(spec.command)
        .current_dir(spec.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PAGER", "cat")
        .env("GIT_PAGER", "cat")
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    // The id is gone once the child has been reaped; keep it for the group.
    let pgid = child.id();
    let (tx, mut rx) = mpsc::channel::<String>(64);
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(tokio::spawn(pump(out, tx.clone())));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(tokio::spawn(pump(err, tx.clone())));
    }
    drop(tx);

    let mut collected = HeadTail::new(spec.max_output_bytes);
    let deadline = tokio::time::sleep(spec.timeout);
    tokio::pin!(deadline);
    let mut status = None;
    let mut pipes_open = true;
    let end = loop {
        tokio::select! {
            chunk = rx.recv(), if pipes_open => match chunk {
                Some(c) => {
                    on_output(&c);
                    collected.push(&c);
                }
                // Both pipes closed; keep waiting for the exit.
                None => pipes_open = false,
            },
            s = child.wait() => {
                status = Some(s?);
                break End::Exited;
            }
            () = &mut deadline => break End::TimedOut,
            () = cancel.cancelled() => break End::Cancelled,
        }
    };
    // Kill whatever is left of the group: the command itself after a timeout
    // or cancel, and background children it left behind after an exit.
    kill_group(&mut child, pgid);
    let status = match status {
        Some(s) => Some(s),
        None => child.wait().await.ok(),
    };
    // Collect what is still in the pipes.
    let drain = async {
        while let Some(c) = rx.recv().await {
            on_output(&c);
            collected.push(&c);
        }
    };
    if tokio::time::timeout(DRAIN_GRACE, drain).await.is_err() {
        for r in &readers {
            r.abort();
        }
    }
    let exit_code = match end {
        End::Exited => status.and_then(|s| s.code()),
        End::TimedOut | End::Cancelled => None,
    };
    Ok(RunOutput {
        output: collected.finish(),
        exit_code,
        end,
    })
}

/// Send SIGKILL to the child's whole process group (its id, taken at spawn,
/// is the group id). Elsewhere, kill the child alone.
fn kill_group(child: &mut Child, pgid: Option<u32>) {
    #[cfg(not(unix))]
    let _ = pgid;
    #[cfg(unix)]
    if let Some(pid) = pgid
        && let Ok(pid) = i32::try_from(pid)
    {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;
        // ESRCH means the group is already gone, which is fine.
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        return;
    }
    let _ = child.start_kill();
}

/// Read a pipe and send its content as UTF-8 text (invalid bytes replaced),
/// never splitting a character across chunks.
async fn pump(mut r: impl AsyncRead + Unpin, tx: mpsc::Sender<String>) {
    let mut buf = vec![0u8; 8192];
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        pending.extend_from_slice(&buf[..n]);
        let text = take_utf8(&mut pending);
        if !text.is_empty() && tx.send(text).await.is_err() {
            return;
        }
    }
    if !pending.is_empty() {
        let _ = tx
            .send(String::from_utf8_lossy(&pending).into_owned())
            .await;
    }
}

/// Take the longest prefix of `buf` that is complete UTF-8 (replacing
/// invalid sequences), leaving an incomplete trailing character in `buf`.
fn take_utf8(buf: &mut Vec<u8>) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(buf) {
            Ok(s) => {
                out.push_str(s);
                buf.clear();
                return out;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                out.push_str(&String::from_utf8_lossy(&buf[..valid]));
                match e.error_len() {
                    // Invalid bytes: replace them and go on.
                    Some(len) => {
                        out.push(char::REPLACEMENT_CHARACTER);
                        buf.drain(..valid + len);
                    }
                    // An incomplete character at the end: keep it for later.
                    None => {
                        buf.drain(..valid);
                        return out;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_split_across_chunks() {
        let bytes = "é".as_bytes();
        let mut buf = vec![b'a', bytes[0]];
        assert_eq!(take_utf8(&mut buf), "a");
        buf.push(bytes[1]);
        assert_eq!(take_utf8(&mut buf), "é");
        assert!(buf.is_empty());
    }

    #[test]
    fn invalid_bytes_are_replaced() {
        let mut buf = vec![b'a', 0xff, b'b'];
        assert_eq!(take_utf8(&mut buf), "a\u{fffd}b");
    }
}
