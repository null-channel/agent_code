//! The child-process transport: line-framed JSON-RPC over a child's stdin
//! and stdout. The SSH transport is this with
//! `ssh -T -- <host> agentcode connect --stdio` (see [`ssh_command`]).

use std::ffi::OsStr;
use std::process::Stdio;
use std::time::Duration;

use futures::StreamExt;
use tokio::process::{Child, Command};

use crate::connection::Connection;
use crate::error::{ConnectError, RecvError};
use crate::line::{DropOnShutdown, line_sink, line_stream};
use crate::peer::PeerInfo;

/// How long to wait for the child to exit after its stdout closes before
/// the stream ends without an exit status.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Spawns `command` and speaks line-framed JSON-RPC over its stdin and
/// stdout.
///
/// stdin and stdout are replaced with pipes; stderr is left as configured
/// (inherited by default, so `ssh` can print its prompts and errors). The
/// child is killed when the connection's reading half is dropped.
///
/// When the child closes its stdout, the stream waits briefly for it to
/// exit; an unsuccessful exit becomes a final [`RecvError::ChildExited`].
/// Closing the connection's sink closes the child's stdin.
pub fn connect_command(mut command: Command) -> Result<Connection, ConnectError> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let mut child = command
        .spawn()
        .map_err(|source| ConnectError::Spawn { program, source })?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(ConnectError::Io(std::io::Error::other(
            "child process has no piped stdin or stdout",
        )));
    };
    let incoming = line_stream(stdout)
        .chain(futures::stream::once(exit_item(child)).filter_map(futures::future::ready));
    Ok(Connection::new(
        PeerInfo::child_process(),
        Box::pin(incoming),
        line_sink(DropOnShutdown::new(stdin)),
    ))
}

async fn exit_item(mut child: Child) -> Option<Result<ac_protocol::Message, RecvError>> {
    match tokio::time::timeout(EXIT_GRACE, child.wait()).await {
        Ok(Ok(status)) if status.success() => None,
        Ok(Ok(status)) => Some(Err(RecvError::ChildExited(status))),
        Ok(Err(e)) => Some(Err(RecvError::Io(e))),
        // Still running with stdout closed; it is killed on drop.
        Err(_) => None,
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
