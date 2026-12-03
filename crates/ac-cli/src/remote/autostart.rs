//! Starting a local server in the background when none is running.
//!
//! The bridge (and any command allowed to) connects to the socket; when no
//! server listens there it takes an exclusive lock next to the socket,
//! checks again (another bridge may have started one meanwhile), and only
//! then starts `agentcode serve --detached`. The new server leaves the
//! caller's session and process group, logs to `server.log` in the data
//! directory, and is waited for until its socket accepts connections. Two
//! bridges starting at once therefore start one server.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ac_net::{ConnectError, Connection, connect_unix};
use nix::fcntl::{Flock, FlockArg};
use tokio::time::Instant;

use crate::error::{CliError, CliResult};
use crate::paths::{Dirs, create_private_dir};

/// How long a started server may take before its socket accepts.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How often the socket is tried while waiting.
const POLL: Duration = Duration::from_millis(50);

/// Connects to the local socket, starting a server first when none is
/// running and `autostart` allows it.
pub async fn connect_local(dirs: &Dirs, autostart: bool) -> CliResult<Connection> {
    match connect_unix(&dirs.socket).await {
        Ok(c) => return Ok(c),
        Err(ConnectError::NotRunning { .. }) if autostart => {}
        Err(ConnectError::NotRunning { .. }) => {
            return Err(CliError::unreachable(format!(
                "no server is running at {}; start one with `agentcode serve`",
                dirs.socket.display()
            )));
        }
        Err(e) => return Err(CliError::unreachable(e.to_string())),
    }
    let lock = lock(dirs).await?;
    let result = start_and_wait(dirs).await;
    drop(lock);
    result
}

/// Takes the start lock, waiting for another starter to finish.
async fn lock(dirs: &Dirs) -> CliResult<Flock<File>> {
    let path = dirs.start_lock();
    if let Some(dir) = path.parent() {
        create_private_dir(dir)
            .map_err(|e| CliError::new(format!("cannot create {}: {e}", dir.display())))?;
    }
    let file = open_lock(&path)?;
    let locked = tokio::task::spawn_blocking(move || Flock::lock(file, FlockArg::LockExclusive))
        .await
        .map_err(|e| CliError::new(format!("waiting for the start lock: {e}")))?;
    locked.map_err(|(_, errno)| CliError::new(format!("cannot lock {}: {errno}", path.display())))
}

fn open_lock(path: &Path) -> CliResult<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(|e| CliError::new(format!("cannot open {}: {e}", path.display())))
}

async fn start_and_wait(dirs: &Dirs) -> CliResult<Connection> {
    // Someone may have started one while we waited for the lock.
    if let Ok(c) = connect_unix(&dirs.socket).await {
        return Ok(c);
    }
    let log = dirs.configured_log_file();
    let mut child = spawn_server(dirs, &log)?;
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        match connect_unix(&dirs.socket).await {
            Ok(c) => {
                // Reap the child when it eventually exits; it is detached.
                tokio::spawn(async move {
                    let _ = child.wait().await;
                });
                return Ok(c);
            }
            Err(ConnectError::NotRunning { .. }) => {}
            Err(e) => return Err(CliError::unreachable(e.to_string())),
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(CliError::unreachable(format!(
                "the server exited during start ({status}); see {}{}",
                log.display(),
                log_tail(&log)
            )));
        }
        if Instant::now() >= deadline {
            return Err(CliError::unreachable(format!(
                "the server did not start within {}s; see {}",
                START_TIMEOUT.as_secs(),
                log.display()
            )));
        }
        tokio::time::sleep(POLL).await;
    }
}

fn spawn_server(dirs: &Dirs, log: &PathBuf) -> CliResult<tokio::process::Child> {
    let exe = std::env::current_exe()
        .map_err(|e| CliError::new(format!("cannot find this program: {e}")))?;
    if let Some(dir) = log.parent() {
        create_private_dir(dir)
            .map_err(|e| CliError::new(format!("cannot create {}: {e}", dir.display())))?;
    }
    let out = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(log)
            .map_err(|e| CliError::new(format!("cannot open {}: {e}", log.display())))?;
        // The mode above applies only to a file it creates; a log an older
        // version left readable is made private too.
        f.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| CliError::new(format!("cannot make {} private: {e}", log.display())))?;
        f
    };
    let err = out.try_clone()?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("serve")
        .arg("--detached")
        .arg("--socket")
        .arg(&dirs.socket)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err))
        .kill_on_drop(false);
    cmd.spawn()
        .map_err(|e| CliError::unreachable(format!("cannot start the server: {e}")))
}

/// The last lines of the log, for an error message.
fn log_tail(log: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(log) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().rev().take(5).collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut s = String::from(":\n");
    for l in lines.into_iter().rev() {
        s.push_str("  ");
        s.push_str(l);
        s.push('\n');
    }
    s.trim_end().to_owned()
}
