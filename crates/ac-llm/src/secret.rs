//! API keys: where they come from, and a wrapper that never prints them.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// An API key. `Debug` prints a placeholder and there is no `Display`, so a
/// key cannot end up in logs or error messages by formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// The key itself, for building the auth header. Crate-internal.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

/// Where an API key is read from. In TOML:
/// `api_key = { env = "ANTHROPIC_API_KEY" }` or
/// `api_key = { file = "/home/me/.config/agentcode/anthropic.key" }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ApiKeySource {
    /// The name of an environment variable.
    Env(String),
    /// A file that must not be readable by group or others (mode 0600).
    File(PathBuf),
}

/// Why a key could not be loaded. Never contains the key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("environment variable {0} is not set or is empty")]
    EnvMissing(String),
    #[error("key file {path} could not be read: {reason}")]
    Unreadable { path: PathBuf, reason: String },
    #[error(
        "key file {path} is readable by group or others (mode {mode:o}); run `chmod 600` on it"
    )]
    TooPermissive { path: PathBuf, mode: u32 },
    #[error("key file {0} is empty")]
    Empty(PathBuf),
}

impl ApiKeySource {
    /// Read the key now.
    pub fn load(&self) -> Result<ApiKey, SecretError> {
        match self {
            ApiKeySource::Env(var) => match std::env::var(var) {
                Ok(v) if !v.trim().is_empty() => Ok(ApiKey(v.trim().to_owned())),
                _ => Err(SecretError::EnvMissing(var.clone())),
            },
            ApiKeySource::File(path) => load_file(path),
        }
    }
}

fn load_file(path: &Path) -> Result<ApiKey, SecretError> {
    let unreadable = |e: std::io::Error| SecretError::Unreadable {
        path: path.to_owned(),
        reason: e.kind().to_string(),
    };
    let meta = std::fs::metadata(path).map_err(unreadable)?;
    check_mode(path, &meta)?;
    let text = std::fs::read_to_string(path).map_err(unreadable)?;
    let key = text.trim();
    if key.is_empty() {
        return Err(SecretError::Empty(path.to_owned()));
    }
    Ok(ApiKey(key.to_owned()))
}

#[cfg(unix)]
fn check_mode(path: &Path, meta: &std::fs::Metadata) -> Result<(), SecretError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(SecretError::TooPermissive {
            path: path.to_owned(),
            mode,
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_mode(_path: &Path, _meta: &std::fs::Metadata) -> Result<(), SecretError> {
    // No POSIX mode bits to check on this platform.
    Ok(())
}
