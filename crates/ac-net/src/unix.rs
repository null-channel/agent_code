//! The Unix socket transport: line framed, authenticated by file
//! permissions (architecture.md section 7).
//!
//! The listener creates the socket's directory with mode 0700 and the socket
//! with mode 0600. A directory that already exists is never changed: it must
//! belong to this user and be writable by nobody else, or binding fails. It holds an exclusive lock on `<socket>.lock` while it
//! runs, so a second server refuses to start ([`BindError::AlreadyRunning`])
//! instead of stealing the socket; a socket left behind by a server that
//! died is removed. Dropping the listener removes the socket.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{FlockOperation, flock};

use crate::connection::Connection;
use crate::error::{BindError, ConnectError};
use crate::line::from_io;
use crate::paths::current_uid;
use crate::peer::{PeerInfo, TransportKind};

/// A listening Unix socket.
#[derive(Debug)]
pub struct UnixListener {
    listener: tokio::net::UnixListener,
    path: PathBuf,
    /// Device and inode of the socket we created, to remove only our own.
    ident: (u64, u64),
    uid: u32,
    /// Held for the listener's lifetime; the lock is released on drop.
    _lock: File,
}

impl UnixListener {
    /// Binds the socket at `path`, creating its directory if needed.
    ///
    /// Fails with [`BindError::AlreadyRunning`] when a live server holds the
    /// socket, [`BindError::NotASocket`] when something else is at `path`,
    /// and [`BindError::UnsafeDirectory`] when the directory is a symlink,
    /// not a directory, owned by another user, or (when it already existed)
    /// writable by group or others. Only a directory created here gets mode
    /// 0700; an existing one is never changed. Must be called inside a
    /// Tokio runtime.
    pub fn bind(path: impl AsRef<Path>) -> Result<Self, BindError> {
        let path = path.as_ref().to_path_buf();
        let uid = current_uid();
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .ok_or_else(|| BindError::InvalidPath { path: path.clone() })?;
        prepare_dir(dir, uid)?;

        let lock = acquire_lock(&path)?;
        remove_stale(&path)?;

        let listener = tokio::net::UnixListener::bind(&path)
            .map_err(BindError::io(format!("binding {}", path.display())))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .map_err(BindError::io(format!("setting mode of {}", path.display())))?;
        let meta = fs::symlink_metadata(&path)
            .map_err(BindError::io(format!("reading {}", path.display())))?;
        Ok(Self {
            listener,
            ident: (meta.dev(), meta.ino()),
            path,
            uid,
            _lock: lock,
        })
    }

    /// The socket path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Accepts the next connection.
    ///
    /// The peer is [`PeerInfo::trusted_local`] when its socket credentials
    /// are this user's or root's.
    pub async fn accept(&self) -> io::Result<Connection> {
        let (stream, _) = self.listener.accept().await?;
        let peer_uid = stream.peer_cred().ok().map(|c| c.uid());
        let mut peer = PeerInfo::new(TransportKind::Unix);
        peer.peer_uid = peer_uid;
        peer.trusted_local = peer_uid.is_some_and(|u| u == self.uid || u == 0);
        let (reader, writer) = stream.into_split();
        Ok(from_io(reader, writer, peer))
    }
}

impl Drop for UnixListener {
    fn drop(&mut self) {
        // Remove the socket only if it is still the one we bound.
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && (meta.dev(), meta.ino()) == self.ident
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Connects to the server's Unix socket.
///
/// Refuses ([`ConnectError::UnsafeDirectory`]) when the socket's directory
/// belongs to another user (other than root) or others can write to it, so
/// a socket planted in a shared temporary directory is never used. A missing
/// or stale socket is [`ConnectError::NotRunning`].
pub async fn connect_unix(path: impl AsRef<Path>) -> Result<Connection, ConnectError> {
    let path = path.as_ref();
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        check_client_dir(dir, current_uid())?;
    }
    let stream = tokio::net::UnixStream::connect(path)
        .await
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                ConnectError::NotRunning {
                    path: path.to_path_buf(),
                }
            }
            _ => ConnectError::Io(e),
        })?;
    let (reader, writer) = stream.into_split();
    let peer = PeerInfo::new(TransportKind::Unix).with_trusted_local(true);
    Ok(from_io(reader, writer, peer))
}

fn unsafe_dir(dir: &Path, reason: impl Into<String>) -> BindError {
    BindError::UnsafeDirectory {
        path: dir.to_path_buf(),
        reason: reason.into(),
    }
}

/// Creates `dir` with mode 0700, or checks an existing one without
/// changing it.
///
/// Only a directory this call created has its mode set. An existing
/// directory (which may be the user's home or any other directory they
/// chose) is left exactly as it is, and must be a real directory owned by
/// `uid` that neither group nor others can write to.
fn prepare_dir(dir: &Path, uid: u32) -> Result<(), BindError> {
    let created = create_dir(dir)?;
    let meta =
        fs::symlink_metadata(dir).map_err(BindError::io(format!("reading {}", dir.display())))?;
    if meta.file_type().is_symlink() {
        return Err(unsafe_dir(dir, "it is a symbolic link"));
    }
    if !meta.is_dir() {
        return Err(unsafe_dir(dir, "it is not a directory"));
    }
    if meta.uid() != uid {
        return Err(unsafe_dir(
            dir,
            format!("it is owned by uid {}, not {uid}", meta.uid()),
        ));
    }
    if created {
        if meta.mode() & 0o777 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .map_err(BindError::io(format!("setting mode of {}", dir.display())))?;
        }
    } else if meta.mode() & 0o022 != 0 {
        return Err(unsafe_dir(
            dir,
            format!(
                "it already exists with mode {:o}, which lets group or others write to it; \
                 remove their write permission or choose another socket path",
                meta.mode() & 0o777
            ),
        ));
    }
    Ok(())
}

/// Creates `dir` (and any missing parents, mode 0700). Returns whether
/// `dir` itself was created by this call; `false` when it already existed.
fn create_dir(dir: &Path) -> Result<bool, BindError> {
    if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(BindError::io(format!("creating {}", parent.display())))?;
    }
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(BindError::Io {
            context: format!("creating {}", dir.display()),
            source: e,
        }),
    }
}

fn check_client_dir(dir: &Path, uid: u32) -> Result<(), ConnectError> {
    let meta = match fs::metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(ConnectError::NotRunning {
                path: dir.to_path_buf(),
            });
        }
        Err(e) => return Err(ConnectError::Io(e)),
    };
    let reason = if meta.uid() != uid && meta.uid() != 0 {
        format!("it is owned by uid {}", meta.uid())
    } else if meta.mode() & 0o022 != 0 {
        format!("its mode {:o} lets others write to it", meta.mode() & 0o777)
    } else {
        return Ok(());
    };
    Err(ConnectError::UnsafeDirectory {
        path: dir.to_path_buf(),
        reason,
    })
}

fn lock_path(socket: &Path) -> PathBuf {
    let mut name = socket.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

fn acquire_lock(socket: &Path) -> Result<File, BindError> {
    let path = lock_path(socket);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(BindError::io(format!("opening {}", path.display())))?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file),
        Err(rustix::io::Errno::WOULDBLOCK) => Err(BindError::AlreadyRunning {
            path: socket.to_path_buf(),
        }),
        Err(e) => Err(BindError::Io {
            context: format!("locking {}", path.display()),
            source: e.into(),
        }),
    }
}

/// Removes a socket left behind by a dead server. A socket that still
/// accepts connections belongs to a live server (one that predates the
/// lock file, or ignores it) and is left alone.
fn remove_stale(path: &Path) -> Result<(), BindError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(BindError::Io {
                context: format!("reading {}", path.display()),
                source: e,
            });
        }
    };
    if !meta.file_type().is_socket() {
        return Err(BindError::NotASocket {
            path: path.to_path_buf(),
        });
    }
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err(BindError::AlreadyRunning {
            path: path.to_path_buf(),
        });
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(BindError::Io {
            context: format!("removing stale socket {}", path.display()),
            source: e,
        }),
    }
}
