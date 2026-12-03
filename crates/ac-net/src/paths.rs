//! Where the local socket lives.
//!
//! `$XDG_RUNTIME_DIR/agentcode/agentcode.sock` (architecture.md section 6).
//! When `XDG_RUNTIME_DIR` is unset or not absolute (macOS, some containers),
//! the fallback is `<temp dir>/agentcode-<uid>/agentcode.sock`. The fallback
//! is safe in a shared `/tmp` because the listener creates the directory
//! with mode 0700 and both sides refuse a directory owned by another user
//! or writable by others.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The directory name under the runtime directory.
pub const SOCKET_DIR_NAME: &str = "agentcode";

/// The socket's file name.
pub const SOCKET_FILE_NAME: &str = "agentcode.sock";

/// This process's real user id.
pub fn current_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// The default socket directory for this user.
pub fn default_socket_dir() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    socket_dir_for(runtime.as_deref(), &std::env::temp_dir(), current_uid())
}

/// The default socket path for this user.
pub fn default_socket_path() -> PathBuf {
    default_socket_dir().join(SOCKET_FILE_NAME)
}

/// The socket directory given a runtime directory (the value of
/// `XDG_RUNTIME_DIR`, if set), a temporary directory and a user id.
pub fn socket_dir_for(runtime_dir: Option<&OsStr>, temp_dir: &Path, uid: u32) -> PathBuf {
    match runtime_dir.map(Path::new) {
        Some(dir) if dir.is_absolute() => dir.join(SOCKET_DIR_NAME),
        _ => temp_dir.join(format!("{SOCKET_DIR_NAME}-{uid}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_runtime_dir_when_absolute() {
        let dir = socket_dir_for(Some(OsStr::new("/run/user/1000")), Path::new("/tmp"), 1000);
        assert_eq!(dir, Path::new("/run/user/1000/agentcode"));
    }

    #[test]
    fn falls_back_to_per_user_temp_dir() {
        let tmp = Path::new("/tmp");
        assert_eq!(
            socket_dir_for(None, tmp, 501),
            Path::new("/tmp/agentcode-501")
        );
        assert_eq!(
            socket_dir_for(Some(OsStr::new("relative/dir")), tmp, 501),
            Path::new("/tmp/agentcode-501")
        );
        assert_eq!(
            socket_dir_for(Some(OsStr::new("")), tmp, 501),
            Path::new("/tmp/agentcode-501")
        );
    }

    #[test]
    fn default_path_ends_with_socket_name() {
        let path = default_socket_path();
        assert!(path.ends_with(SOCKET_FILE_NAME));
        assert!(path.is_absolute());
    }
}
