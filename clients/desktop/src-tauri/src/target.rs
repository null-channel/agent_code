//! What the web view may ask the shell to connect to. WebSocket servers are
//! not here: the web view reaches them itself, as a browser does.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Stdio;

use ac_net::{Connection, connect_command, ssh_command};
use serde::Deserialize;

use crate::local::{LocalServer, create_private_dir};

/// The program run on the far side of an ssh connection.
pub const REMOTE_PROGRAM: &str = "agentcode";

/// A server reached through the shell.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    /// The local server's Unix socket; started when not running.
    Local {},
    /// `ssh -T -- <host> agentcode connect --stdio`.
    Ssh { host: String },
}

/// Why a target could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("not a usable ssh host: {0}")]
    BadHost(String),
    #[error(transparent)]
    Local(#[from] crate::local::LocalError),
    #[error("cannot run ssh to {host}: {reason}")]
    Ssh { host: String, reason: String },
}

/// Checks an ssh destination: `host`, `user@host` or an alias from
/// `~/.ssh/config`. No spaces or control characters, and it may not start
/// with `-` (it would be read as an option; `ssh_command` also puts `--`
/// before it).
pub fn check_ssh_host(host: &str) -> Result<(), OpenError> {
    let bad = |why: &str| Err(OpenError::BadHost(format!("{host:?}: {why}")));
    if host.is_empty() {
        return bad("empty");
    }
    if host.len() > 255 {
        return bad("too long");
    }
    if host.starts_with('-') {
        return bad("starts with '-'");
    }
    if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return bad("contains spaces or control characters");
    }
    // Not an `ssh://` URI or a path, which ssh would read differently.
    if host.contains('/') {
        return bad("contains '/'");
    }
    Ok(())
}

/// Opens a connection to `target`.
///
/// For ssh, the child's standard error (ssh's own messages, such as a
/// refused key) is appended to `ssh_log` so the reason for a failure can be
/// shown; see [`stderr_tail`].
pub async fn open(
    target: &Target,
    local: &LocalServer,
    ssh_log: &Path,
) -> Result<Connection, OpenError> {
    match target {
        Target::Local {} => Ok(local.connect().await?),
        Target::Ssh { host } => {
            check_ssh_host(host)?;
            let fail = |reason: String| OpenError::Ssh {
                host: host.clone(),
                reason,
            };
            let mut command = ssh_command(host, REMOTE_PROGRAM);
            command.stderr(open_log(ssh_log).map_err(|e| fail(e.to_string()))?);
            connect_command(command).map_err(|e| fail(e.to_string()))
        }
    }
}

fn open_log(path: &Path) -> std::io::Result<Stdio> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    Ok(Stdio::from(file))
}

/// The size of the ssh log now, to read only what one connection adds.
pub fn log_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// The last non-empty line written to the ssh log after `from` bytes, to
/// add to a close reason.
pub fn stderr_tail(path: &Path, from: u64) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let start = usize::try_from(from).ok().filter(|s| *s <= bytes.len())?;
    let text = String::from_utf8_lossy(&bytes[start..]);
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
