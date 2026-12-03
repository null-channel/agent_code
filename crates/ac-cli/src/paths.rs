//! Where things live: config and data directories, the socket, the servers
//! file, tokens, the server log and pid file.

use std::path::{Path, PathBuf};

use ac_server::config::ConfigPaths;

use crate::error::{CliError, CliResult};

/// Overrides the socket path.
pub const SOCKET_ENV: &str = "AGENTCODE_SOCKET";

/// The directories and files the binary uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// `$XDG_CONFIG_HOME/agentcode`.
    pub config_dir: PathBuf,
    /// `$XDG_DATA_HOME/agentcode` (before `server.data_dir` applies).
    pub data_dir: PathBuf,
    /// The local server's socket.
    pub socket: PathBuf,
}

impl Dirs {
    /// From the environment, with an optional socket override.
    pub fn from_env(socket: Option<&Path>) -> CliResult<Self> {
        let p = ConfigPaths::from_env().map_err(|e| CliError::new(e.to_string()))?;
        let socket = socket
            .map(Path::to_path_buf)
            .or_else(|| {
                std::env::var_os(SOCKET_ENV)
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(ac_net::default_socket_path);
        Ok(Self {
            config_dir: p.config_dir,
            data_dir: p.data_dir,
            socket,
        })
    }

    /// As the server's configuration loader sees them.
    pub fn config_paths(&self) -> ConfigPaths {
        ConfigPaths {
            config_dir: self.config_dir.clone(),
            data_dir: self.data_dir.clone(),
        }
    }

    /// `servers.toml`: named remote servers.
    pub fn servers_file(&self) -> PathBuf {
        self.config_dir.join("servers.toml")
    }

    /// The log a server started in the background writes.
    pub fn log_file(&self) -> PathBuf {
        self.data_dir.join("server.log")
    }

    /// The lock two bridges take so only one starts a server.
    pub fn start_lock(&self) -> PathBuf {
        let mut name = self.socket.as_os_str().to_owned();
        name.push(".start");
        PathBuf::from(name)
    }

    /// The running server's process id, next to its socket.
    pub fn pid_file(&self) -> PathBuf {
        let mut name = self.socket.as_os_str().to_owned();
        name.push(".pid");
        PathBuf::from(name)
    }
}

/// The model catalog `models refresh` writes, laid over the bundled one.
pub fn catalog_file(data_dir: &Path) -> PathBuf {
    data_dir.join("models.json")
}

/// Expands a leading `~/` with `$HOME`.
pub fn expand_home(p: &Path) -> PathBuf {
    if let Ok(rest) = p.strip_prefix("~")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    p.to_path_buf()
}

/// Creates a directory and its parents with mode 0700.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Writes a file with mode 0600 (replacing it).
pub fn write_private_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        create_private_dir(parent)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(contents)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_and_pid_sit_next_to_the_socket() {
        let d = Dirs {
            config_dir: "/c".into(),
            data_dir: "/d".into(),
            socket: "/run/a/agentcode.sock".into(),
        };
        assert_eq!(d.start_lock(), Path::new("/run/a/agentcode.sock.start"));
        assert_eq!(d.pid_file(), Path::new("/run/a/agentcode.sock.pid"));
        assert_eq!(d.servers_file(), Path::new("/c/servers.toml"));
    }
}
