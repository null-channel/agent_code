//! A private OpenSSH agent for a single fixed deployment. Only ssh-add
//! receives private key bytes, via an anonymous pipe.
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};

use super::worker::Group;
use crate::config::deployment::Ssh;

fn failed() -> io::Error {
    io::Error::other("cannot start the deployment SSH agent or load its OpenSSH key")
}

fn program(path: &str, socket: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_clear()
        .current_dir("/")
        .env("SSH_AUTH_SOCK", socket)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    cmd
}

fn start(cmd: &mut Command) -> io::Result<(Child, Group)> {
    let child = cmd.spawn().map_err(|_| failed())?;
    let group = Group::new(&child)?;
    Ok((child, group))
}

async fn load(socket: &Path, key: &str, lifetime: u64) -> io::Result<(Child, Group)> {
    let (mut agent, group) = start(
        program("/usr/bin/ssh-agent", socket)
            .args(["-D", "-P", "", "-t", &lifetime.to_string(), "-a"])
            .arg(socket),
    )?;
    for _ in 0..200 {
        if agent.try_wait()?.is_some() {
            return Err(failed());
        }
        if tokio::net::UnixStream::connect(socket).await.is_ok() {
            let (mut add, _group) = start(
                program("/usr/bin/ssh-add", socket)
                    .arg("-")
                    .stdin(Stdio::piped()),
            )?;
            let mut input = add.stdin.take().ok_or_else(failed)?;
            input
                .write_all(key.trim_end().as_bytes())
                .await
                .map_err(|_| failed())?;
            input.write_all(b"\n").await.map_err(|_| failed())?;
            drop(input);
            if !add.wait().await.map_err(|_| failed())?.success() {
                return Err(failed());
            }
            return Ok((agent, group));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(failed())
}

fn client(socket: &Path, ssh: &Ssh) -> Command {
    let mut cmd = program("/usr/bin/ssh", socket);
    // Ignore local config (including Match exec, proxy commands and multiplexing).
    // The server user's known_hosts must already contain this host.
    cmd.args([
        "-F",
        "/dev/null",
        "-a",
        "-T",
        "-n",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oUpdateHostKeys=no",
        "-oIdentityFile=none",
        "-oPreferredAuthentications=publickey",
        "-oClearAllForwardings=yes",
        "-p",
        &ssh.port.to_string(),
        "-l",
        &ssh.user,
        "--",
        &ssh.host,
        &ssh.script,
    ]);
    cmd
}

pub(super) async fn deploy(
    config_dir: &Path,
    ssh: &Ssh,
    key: &str,
    lifetime: u64,
) -> io::Result<()> {
    let dir = tempfile::Builder::new()
        .prefix("ac-ssh-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        // Even an agent granted access to /tmp must not be able to replace this socket.
        .tempdir_in(config_dir)
        .map_err(|_| failed())?;
    let socket = dir.path().join("agent");
    let (_agent, _agent_group) = load(&socket, key, lifetime).await?;
    let (mut child, _client_group) = start(&mut client(&socket, ssh))?;
    if !child.wait().await.map_err(|_| failed())?.success() {
        return Err(io::Error::other(
            "SSH deployment failed. Check known_hosts, the deploy key and the remote script",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn isolated_agent_loads_a_disposable_key_and_stops_on_drop() {
        if !["ssh-agent", "ssh-add", "ssh-keygen"]
            .iter()
            .all(|bin| Path::new("/usr/bin").join(bin).exists())
        {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let socket = tmp.path().join("agent");
        let key = tmp.path().join("test");
        assert!(
            Command::new("/usr/bin/ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(&key)
                .status()
                .await
                .unwrap()
                .success()
        );
        let material = std::fs::read_to_string(key).unwrap();
        let (mut agent, group) = load(&socket, &material, 30).await.unwrap();
        assert!(
            program("/usr/bin/ssh-add", &socket)
                .arg("-l")
                .status()
                .await
                .unwrap()
                .success()
        );
        drop(group);
        tokio::time::timeout(Duration::from_secs(2), agent.wait())
            .await
            .unwrap()
            .unwrap();
        assert!(tokio::net::UnixStream::connect(socket).await.is_err());
    }
}
