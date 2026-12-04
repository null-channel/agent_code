//! `agentcode stop`: stops the local server.
//!
//! The server runs detached and outlives the program that started it, so a
//! newly installed program finds the old one still serving. `stop` ends it
//! with SIGTERM (the server's own orderly stop: sessions are kept, a
//! running turn is recorded as interrupted) and waits until it is gone; the
//! next command, editor or app that needs a server starts one.
//!
//! `--if-older` stops it only when it was built before this program (see
//! [`crate::build_time`]), and `--if-idle` only when no session has a turn
//! running or a request waiting. Together they are what the desktop app
//! runs when it starts: an older server with nothing going on is replaced
//! without a word, and one that is busy is left for the person to restart.
//!
//! Which process to stop comes from the socket itself (the credentials of
//! the process listening on it), and from the pid file only when the
//! platform does not say. Nothing is stopped by name.

use std::path::Path;
use std::time::Duration;

use ac_client::ConnectionStatus;
use ac_net::{ConnectError, connect_unix};
use ac_protocol::Timestamp;
use ac_protocol::methods::{SessionList, SessionListParams};
use ac_protocol::model::SessionStatus;
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde::Serialize;
use tokio::time::Instant;

use super::Ctx;
use crate::build_time;
use crate::cli::StopArgs;
use crate::error::{CliError, CliResult};
use crate::output::{print_json, println_out};
use crate::remote::{self, Target};

/// How long the server may take to stop.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
/// How often it is looked at while stopping.
const POLL: Duration = Duration::from_millis(50);

/// What `stop` found and did, as `--json` prints it.
#[derive(Debug, Serialize)]
struct Outcome {
    /// `stopped`, or why nothing was stopped: `not_running`, `current`
    /// (not older than this program), `unknown` (this program does not
    /// know when it was built) or `busy`.
    state: &'static str,
    /// True when a server was stopped.
    stopped: bool,
    /// The stopped server's process id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<i32>,
    /// When the running server was built, when it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    server_built_at: Option<Timestamp>,
    /// When this program was built, when it knows.
    #[serde(skip_serializing_if = "Option::is_none")]
    built_at: Option<Timestamp>,
    /// True when the server was built before this program, or does not say
    /// when it was built.
    older: bool,
    /// Sessions with a turn running or a request waiting.
    busy: usize,
}

impl Outcome {
    fn sentence(&self, socket: &Path) -> String {
        match self.state {
            "stopped" => match self.pid {
                Some(pid) => format!("Stopped the server (process {pid})."),
                None => "Stopped the server.".to_owned(),
            },
            "not_running" => format!("No server is running at {}.", socket.display()),
            "current" => {
                "The server is not older than this program; it was left running.".to_owned()
            }
            "unknown" => "This program does not know when it was built, so it cannot tell whether \
                          the server is older; the server was left running."
                .to_owned(),
            _ => format!(
                "The server was left running: {} {} a turn running or a request waiting.",
                self.busy,
                if self.busy == 1 {
                    "session has"
                } else {
                    "sessions have"
                }
            ),
        }
    }
}

/// True when a server built at `server` should give way to a program built
/// at `mine`: it was built earlier, or does not say (it is from before
/// servers said). `None` when this program cannot tell.
pub(crate) fn is_older(server: Option<Timestamp>, mine: Option<Timestamp>) -> Option<bool> {
    let mine = mine?;
    Some(server.is_none_or(|s| s < mine))
}

/// `agentcode stop`.
pub async fn stop(ctx: &Ctx, args: StopArgs) -> CliResult {
    let target = remote::target::resolve(&ctx.global, &ctx.dirs, false)?;
    let Target::Local { socket, .. } = &target else {
        return Err(CliError::new(
            "stop works on the local server only; stop a remote server where it runs",
        ));
    };
    let outcome = decide_and_stop(ctx, &target, socket, &args).await?;
    if ctx.json() {
        print_json(&outcome)
    } else {
        println_out(&outcome.sentence(socket))
    }
}

async fn decide_and_stop(
    ctx: &Ctx,
    target: &Target,
    socket: &Path,
    args: &StopArgs,
) -> CliResult<Outcome> {
    let mine = build_time::built_at();
    let mut outcome = Outcome {
        state: "not_running",
        stopped: false,
        pid: None,
        server_built_at: None,
        built_at: mine,
        older: false,
        busy: 0,
    };
    match connect_unix(socket).await {
        Ok(conn) => drop(conn),
        Err(ConnectError::NotRunning { .. }) => return Ok(outcome),
        Err(e) => return Err(CliError::unreachable(e.to_string())),
    }
    let client = remote::client(target, &ctx.dirs).await?;
    let ConnectionStatus::Connected(hello) = client.status() else {
        return Err(CliError::unreachable("the server closed the connection"));
    };
    let server = hello.initialize.server.built_at;
    outcome.server_built_at = server;
    let older = is_older(server, mine);
    outcome.older = older == Some(true);
    if args.if_older {
        match older {
            Some(true) => {}
            Some(false) => {
                outcome.state = "current";
                client.close();
                return Ok(outcome);
            }
            None => {
                outcome.state = "unknown";
                client.close();
                return Ok(outcome);
            }
        }
    }
    outcome.busy = client
        .call::<SessionList>(SessionListParams {
            cursor: None,
            limit: Some(200),
            project_id: None,
            status: Some(vec![SessionStatus::Running, SessionStatus::Waiting]),
            include_archived: true,
        })
        .await?
        .items
        .len();
    client.close();
    if args.if_idle && outcome.busy > 0 {
        outcome.state = "busy";
        return Ok(outcome);
    }
    let pid_file = ctx.dirs.pid_file();
    let Some(pid) = server_pid(socket, &pid_file).await else {
        return Err(CliError::new(format!(
            "cannot tell which process serves {}: the system does not say and {} does not either",
            socket.display(),
            pid_file.display()
        )));
    };
    stop_process(pid, socket, &pid_file).await?;
    outcome.state = "stopped";
    outcome.stopped = true;
    outcome.pid = Some(pid);
    Ok(outcome)
}

/// The process listening on `socket`: from the socket's own credentials,
/// else from the pid file the server writes.
async fn server_pid(socket: &Path, pid_file: &Path) -> Option<i32> {
    let from_socket = match tokio::net::UnixStream::connect(socket).await {
        Ok(stream) => stream.peer_cred().ok().and_then(|c| c.pid()),
        Err(_) => None,
    };
    from_socket
        .or_else(|| named_in(pid_file))
        .filter(|pid| *pid > 1 && u32::try_from(*pid).is_ok_and(|p| p != std::process::id()))
}

fn named_in(pid_file: &Path) -> Option<i32> {
    std::fs::read_to_string(pid_file).ok()?.trim().parse().ok()
}

/// Asks the server to stop and waits until it has: its socket no longer
/// accepts and the process is gone (or, where it cannot be seen to go
/// because its parent has not collected it yet, it has removed its pid
/// file, which is the last thing it does).
async fn stop_process(pid: i32, socket: &Path, pid_file: &Path) -> CliResult {
    let had_pid_file = named_in(pid_file) == Some(pid);
    match kill(Pid::from_raw(pid), Signal::SIGTERM) {
        Ok(()) | Err(Errno::ESRCH) => {}
        Err(e) => {
            return Err(CliError::new(format!(
                "cannot stop the server (process {pid}): {e}"
            )));
        }
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        let exited = !alive(pid) || (had_pid_file && named_in(pid_file) != Some(pid));
        if exited && !accepting(socket).await {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(CliError::new(format!(
                "the server (process {pid}) did not stop within {}s",
                STOP_TIMEOUT.as_secs()
            )));
        }
        tokio::time::sleep(POLL).await;
    }
}

fn alive(pid: i32) -> bool {
    !matches!(kill(Pid::from_raw(pid), None), Err(Errno::ESRCH))
}

async fn accepting(socket: &Path) -> bool {
    tokio::net::UnixStream::connect(socket).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> Option<Timestamp> {
        Timestamp::from_unix_millis(secs * 1000)
    }

    #[test]
    fn a_server_is_older_when_built_earlier_or_when_it_does_not_say() {
        assert_eq!(is_older(at(100), at(200)), Some(true));
        assert_eq!(is_older(None, at(200)), Some(true));
        assert_eq!(is_older(at(200), at(200)), Some(false));
        assert_eq!(is_older(at(300), at(200)), Some(false));
    }

    #[test]
    fn a_program_that_does_not_know_its_own_build_time_cannot_tell() {
        assert_eq!(is_older(at(100), None), None);
        assert_eq!(is_older(None, None), None);
    }
}
