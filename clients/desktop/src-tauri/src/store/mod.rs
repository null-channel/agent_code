//! What the app keeps, in its data directory instead of the web view's
//! storage:
//!
//! | File | Holds |
//! |------|-------|
//! | `servers.json` | the server list (id, name, URL) and the current server |
//! | credential store, else `tokens.json` | each server's token, by server id |
//! | `settings.json` | the web app's other preferences (theme, notifications) |
//!
//! Every file is mode 0600 in a 0700 directory and replaced atomically.

mod files;
pub mod probe;
pub mod secrets;
mod servers;
mod settings;

use std::path::{Path, PathBuf};

pub use probe::{KeychainProbe, PROBE_LIMIT};
pub use secrets::{Keychain, OsKeychain, SecretStoreKind, Secrets};
pub use servers::{SavedServer, ServerStore, ServersState};
pub use settings::Settings;

/// Why the app's files could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is not readable: {reason}")]
    Corrupt { path: PathBuf, reason: String },
    #[error("invalid server list: {0}")]
    Invalid(String),
}

impl StoreError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

#[cfg(test)]
mod tests;
