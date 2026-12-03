//! Where things live: config and data directories, the socket, the servers
//! file, tokens, the server log and pid file.

use std::path::{Path, PathBuf};

use ac_server::config::ConfigPaths;

use crate::error::{CliError, CliResult};

/// Overrides the socket path.
pub const SOCKET_ENV: &str = "AGENTCODE_SOCKET";

/// The log file a background server writes, in its data directory.
const LOG_FILE: &str = "server.log";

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

    /// The log a server started in the background writes, in the default
    /// data directory. See [`Dirs::configured_log_file`].
    pub fn log_file(&self) -> PathBuf {
        self.data_dir.join(LOG_FILE)
    }

    /// The server log in the data directory the configuration chooses
    /// (`server.data_dir`), where the started server keeps its database
    /// too. Falls back to [`Dirs::log_file`] when the configuration does
    /// not load (the server will then refuse to start and say why).
    pub fn configured_log_file(&self) -> PathBuf {
        match ac_server::config::load(self.config_paths(), None) {
            Ok(c) => c.paths.data_dir.join(LOG_FILE),
            Err(_) => self.log_file(),
        }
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

/// Creates a directory private to the user (mode 0700), and makes an
/// existing one private when group or others have any access to it.
/// Returns the mode it had when it was tightened, so the caller can say so.
pub fn ensure_private_dir(dir: &Path) -> std::io::Result<Option<u32>> {
    use std::os::unix::fs::PermissionsExt;
    create_private_dir(dir)?;
    let mode = std::fs::metadata(dir)?.permissions().mode() & 0o777;
    if mode & 0o077 == 0 {
        return Ok(None);
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(Some(mode))
}

/// Makes a file that exists readable and writable by the user only. A file
/// that does not exist is left alone.
pub fn make_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(m) if m.permissions().mode() & 0o077 != 0 => {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// The files SQLite keeps next to a database.
const DB_SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Makes the database and the files SQLite keeps beside it private before
/// the store opens it: the database is created empty with mode 0600 when
/// missing (SQLite takes an empty file as a new database), and existing
/// ones lose any group or other access. SQLite creates its `-wal`, `-shm`
/// and `-journal` files with the database file's mode, so they are 0600
/// too. Run it again after opening to cover files an older version left.
pub fn private_database(db: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(db)?;
    make_private(db)?;
    for suffix in DB_SIDE_FILES {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        make_private(Path::new(&name))?;
    }
    Ok(())
}

/// Reads a file that holds a secret or says where secrets are (a token
/// file, `servers.toml`), refusing one that other users can read or change,
/// or that belongs to someone else. `what` names it in messages. The mode is
/// checked on the open file, so it is the file that is read.
pub fn read_private_file(path: &Path, what: &str) -> CliResult<String> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut f = std::fs::File::open(path)
        .map_err(|e| CliError::new(format!("cannot read {what} {}: {e}", path.display())))?;
    let meta = f
        .metadata()
        .map_err(|e| CliError::new(format!("cannot read {what} {}: {e}", path.display())))?;
    let uid = ac_net::current_uid();
    if meta.uid() != uid {
        return Err(CliError::new(format!(
            "{what} {} belongs to uid {}, not you; refusing to use it. Make it yours with \
             `chown {uid} {}`, or use one of your own",
            path.display(),
            meta.uid(),
            shell_word(path)
        )));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(CliError::new(format!(
            "{what} {} can be read or changed by other users (mode {mode:o}); refusing to use \
             it. Make it private with `chmod 600 {}`",
            path.display(),
            shell_word(path)
        )));
    }
    let mut text = String::new();
    f.read_to_string(&mut text)
        .map_err(|e| CliError::new(format!("cannot read {what} {}: {e}", path.display())))?;
    Ok(text)
}

/// A path quoted for a POSIX shell when it needs quoting, for commands a
/// message tells the person to run.
fn shell_word(path: &Path) -> String {
    let s = path.to_string_lossy();
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+,:@~".contains(c))
    {
        return s.into_owned();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Writes a file with mode 0600, replacing it. The contents go to a new
/// file with an unguessable name, created 0600 and exclusively, which is
/// then renamed over `path`. Writing into an existing file instead would
/// let anyone who opened it while it was readable (an older, looser token
/// file) read the new secret through the descriptor they still hold, and
/// would follow a symbolic link planted at `path`.
pub fn write_private_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let parent = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => {
            create_private_dir(parent)?;
            parent
        }
        None => Path::new("."),
    };
    // `tempfile` creates the file O_EXCL with mode 0600 and a random name.
    let mut tmp = tempfile::Builder::new()
        .prefix(".agentcode-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    tmp.as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    tmp.write_all(contents)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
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

    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn chmod(p: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_loose_data_directory_is_tightened_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("a/b");
        assert_eq!(ensure_private_dir(&fresh).unwrap(), None);
        assert_eq!(mode(&fresh), 0o700);
        let loose = dir.path().join("srv");
        std::fs::create_dir(&loose).unwrap();
        chmod(&loose, 0o755);
        assert_eq!(ensure_private_dir(&loose).unwrap(), Some(0o755));
        assert_eq!(mode(&loose), 0o700);
        assert_eq!(ensure_private_dir(&loose).unwrap(), None);
    }

    #[test]
    fn the_database_and_its_side_files_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("agentcode.db");
        private_database(&db).unwrap();
        assert_eq!(mode(&db), 0o600);
        // Files an older version left readable.
        chmod(&db, 0o644);
        let wal = dir.path().join("agentcode.db-wal");
        std::fs::write(&wal, "").unwrap();
        chmod(&wal, 0o644);
        private_database(&db).unwrap();
        assert_eq!(mode(&db), 0o600);
        assert_eq!(mode(&wal), 0o600);
    }

    #[test]
    fn a_secret_file_others_can_read_is_refused_with_the_fix() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("my token");
        std::fs::write(&f, "act_secret\n").unwrap();
        chmod(&f, 0o644);
        let err = read_private_file(&f, "token file").unwrap_err();
        assert!(err.message.contains("mode 644"), "{err}");
        assert!(
            err.message
                .contains(&format!("`chmod 600 '{}'`", f.display())),
            "{err}"
        );
        assert!(!err.message.contains("act_secret"), "{err}");
        chmod(&f, 0o640);
        assert!(read_private_file(&f, "token file").is_err());
        chmod(&f, 0o600);
        assert_eq!(read_private_file(&f, "token file").unwrap(), "act_secret\n");
    }

    #[test]
    fn private_files_are_private_even_when_they_existed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        std::fs::write(&f, "old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private_file(&f, b"act_secret\n").unwrap();
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "act_secret\n");
    }

    #[test]
    fn a_descriptor_opened_on_the_old_loose_file_cannot_read_the_new_secret() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        std::fs::write(&f, "old").unwrap();
        chmod(&f, 0o644);
        // Another user opened it while it was readable and keeps it open.
        let mut held = std::fs::File::open(&f).unwrap();
        write_private_file(&f, b"act_secret\n").unwrap();
        let mut seen = String::new();
        held.read_to_string(&mut seen).unwrap();
        assert_eq!(seen, "old");
        assert_eq!(mode(&f), 0o600);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "act_secret\n");
        // No temporary file is left beside it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_symbolic_link_at_the_path_is_replaced_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        let f = dir.path().join("token");
        std::os::unix::fs::symlink(&victim, &f).unwrap();
        write_private_file(&f, b"act_secret\n").unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert!(!std::fs::symlink_metadata(&f).unwrap().is_symlink());
        assert_eq!(mode(&f), 0o600);
    }
}
