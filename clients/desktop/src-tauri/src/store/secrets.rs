//! Where tokens are kept: the operating system's credential store (Keychain,
//! the Secret Service, Credential Manager) when one is available, otherwise a
//! file only the user can read (`tokens.json`, mode 0600, in a 0700
//! directory).
//!
//! [`Secrets`] tries the credential store first for every operation and falls
//! back to the file when the store fails, so a machine whose Secret Service
//! is missing or locked still keeps its tokens. A token is never in both: a
//! successful write to the credential store removes the file's copy.
//!
//! Whether there is a credential store at all is found out off the start-up
//! path ([`KeychainProbe`]): the first use of a token waits for it, for at
//! most a few seconds, and then uses the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::StoreError;
use super::files::{read_json, write_private_json};
use super::probe::KeychainProbe;

/// The credential store's service name for this app's entries.
pub const SERVICE: &str = "dev.agentcode.desktop";

/// A credential store that may be missing or failing.
pub trait Keychain: Send + Sync {
    /// `Ok(None)` when there is no entry.
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// Succeeds when there was no entry.
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// Which store a token went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretStoreKind {
    Keychain,
    File,
    /// The probe has not answered yet (only from [`Secrets::preferred`]).
    Checking,
}

/// Tokens by server id.
pub struct Secrets {
    keychain: Arc<KeychainProbe>,
    file: PathBuf,
}

impl Secrets {
    /// `keychain` is `None` when the platform has no usable credential store;
    /// `file` is the fallback file.
    pub fn new(keychain: Option<Box<dyn Keychain>>, file: PathBuf) -> Self {
        Self::probing(KeychainProbe::ready(keychain), file)
    }

    /// Tokens with the credential store a running probe finds.
    pub fn probing(keychain: Arc<KeychainProbe>, file: PathBuf) -> Self {
        Self { keychain, file }
    }

    /// The store new tokens go to first, without waiting for the probe.
    pub fn preferred(&self) -> SecretStoreKind {
        self.keychain.peek().unwrap_or(SecretStoreKind::Checking)
    }

    pub fn file_path(&self) -> &Path {
        &self.file
    }

    fn read_file(&self) -> Result<BTreeMap<String, String>, StoreError> {
        Ok(read_json(&self.file)?.unwrap_or_default())
    }

    fn write_file(&self, map: &BTreeMap<String, String>) -> Result<(), StoreError> {
        if map.is_empty() {
            return match std::fs::remove_file(&self.file) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StoreError::io(&self.file, e)),
            };
        }
        write_private_json(&self.file, map)
    }

    /// The token for `id`, from the credential store or the file.
    pub fn get(&self, id: &str) -> Result<Option<String>, StoreError> {
        if let Some(k) = self.keychain.get() {
            match k.get(id) {
                Ok(Some(t)) => return Ok(Some(t)),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "credential store read failed; trying the file")
                }
            }
        }
        Ok(self.read_file()?.get(id).cloned())
    }

    /// Stores the token for `id`. Returns where it went.
    pub fn set(&self, id: &str, token: &str) -> Result<SecretStoreKind, StoreError> {
        if let Some(k) = self.keychain.get() {
            match k.set(id, token) {
                Ok(()) => {
                    let mut map = self.read_file()?;
                    if map.remove(id).is_some() {
                        self.write_file(&map)?;
                    }
                    return Ok(SecretStoreKind::Keychain);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "credential store write failed; using the file");
                }
            }
        }
        let mut map = self.read_file()?;
        if map.get(id).map(String::as_str) != Some(token) {
            map.insert(id.to_owned(), token.to_owned());
            self.write_file(&map)?;
        }
        Ok(SecretStoreKind::File)
    }

    /// Forgets the token for `id` everywhere.
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        if let Some(k) = self.keychain.get()
            && let Err(e) = k.delete(id)
        {
            tracing::warn!(error = %e, "credential store delete failed");
        }
        let mut map = self.read_file()?;
        if map.remove(id).is_some() {
            self.write_file(&map)?;
        }
        Ok(())
    }
}

/// The platform credential store through the `keyring` crate, when it
/// initialises.
pub struct OsKeychain;

impl OsKeychain {
    /// Probes the credential store on a thread of its own, for
    /// [`Secrets::probing`]; uses of tokens wait for it up to `limit`.
    pub fn probe_in_background(limit: std::time::Duration) -> Arc<KeychainProbe> {
        KeychainProbe::spawn(Self::probe, limit)
    }

    /// The credential store, or `None` when this machine has none that works
    /// (no Secret Service running, for example). Blocks while it is asked.
    pub fn probe() -> Option<Box<dyn Keychain>> {
        if let Err(e) = keyring::Entry::store_status() {
            tracing::info!(error = %e, "no credential store; tokens go to a private file");
            return None;
        }
        // A read shows whether the store answers at all (a Secret Service
        // that is installed but not running fails here).
        match OsKeychain.get("probe") {
            Ok(_) => Some(Box::new(OsKeychain)),
            Err(e) => {
                tracing::info!(error = %e, "credential store unusable; tokens go to a private file");
                None
            }
        }
    }
}

impl Keychain for OsKeychain {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        entry.set_password(secret).map_err(|e| e.to_string())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}
