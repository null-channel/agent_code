//! The web app's other preferences (theme, notification choices), as the
//! string keys and values it would have put in `localStorage`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::StoreError;
use super::files::{read_json, write_private_json};

const MAX_KEYS: usize = 256;
const MAX_KEY: usize = 256;
const MAX_VALUE: usize = 256 * 1024;

/// `settings.json`.
pub struct Settings {
    file: PathBuf,
    lock: Mutex<()>,
}

impl Settings {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            lock: Mutex::new(()),
        }
    }

    /// Every key and value. A missing file has none.
    pub fn load(&self) -> Result<BTreeMap<String, String>, StoreError> {
        Ok(read_json(&self.file)?.unwrap_or_default())
    }

    /// Sets a key, or removes it when `value` is `None`.
    pub fn set(&self, key: &str, value: Option<&str>) -> Result<(), StoreError> {
        if key.is_empty() || key.len() > MAX_KEY || key.chars().any(char::is_control) {
            return Err(StoreError::Invalid(format!(
                "{key:?} is not a setting's name"
            )));
        }
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut map = self.load()?;
        match value {
            Some(v) => {
                if v.len() > MAX_VALUE {
                    return Err(StoreError::Invalid(format!(
                        "the value of {key:?} is too long"
                    )));
                }
                if map.get(key).map(String::as_str) == Some(v) {
                    return Ok(());
                }
                if !map.contains_key(key) && map.len() >= MAX_KEYS {
                    return Err(StoreError::Invalid(format!(
                        "more than {MAX_KEYS} settings"
                    )));
                }
                map.insert(key.to_owned(), v.to_owned());
            }
            None => {
                if map.remove(key).is_none() {
                    return Ok(());
                }
            }
        }
        write_private_json(&self.file, &map)
    }
}
