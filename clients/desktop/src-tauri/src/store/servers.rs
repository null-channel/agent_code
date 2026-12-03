//! The server list: `servers.json` for names and URLs, [`Secrets`] for tokens.
//!
//! The web view exchanges the whole list with tokens included
//! ([`ServersState`]); this module splits it. A token never reaches
//! `servers.json`.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::StoreError;
use super::files::{read_json, write_private_json};
use super::secrets::Secrets;

/// The file format's version.
const VERSION: u32 = 1;
/// Upper bounds that keep a broken page from filling the disk.
const MAX_SERVERS: usize = 200;
const MAX_FIELD: usize = 4096;

/// One server, as the web view sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedServer {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// The whole list, as the web view sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServersState {
    pub servers: Vec<SavedServer>,
    pub current_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileServer {
    id: String,
    name: String,
    url: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServersFile {
    version: u32,
    current_id: Option<String>,
    servers: Vec<FileServer>,
}

/// The server list on disk.
pub struct ServerStore {
    file: PathBuf,
    secrets: Secrets,
    /// The last state loaded or saved, to write only what changed.
    last: Mutex<Option<ServersState>>,
}

impl ServerStore {
    pub fn new(file: PathBuf, secrets: Secrets) -> Self {
        Self {
            file,
            secrets,
            last: Mutex::new(None),
        }
    }

    pub fn secrets(&self) -> &Secrets {
        &self.secrets
    }

    /// The list with each server's token. A missing file is an empty list.
    pub fn load(&self) -> Result<ServersState, StoreError> {
        let file: Option<ServersFile> = read_json(&self.file)?;
        let Some(file) = file else {
            let state = ServersState::default();
            self.remember(&state);
            return Ok(state);
        };
        if file.version != VERSION {
            return Err(StoreError::Corrupt {
                path: self.file.clone(),
                reason: format!("version {} is not {VERSION}", file.version),
            });
        }
        let mut servers = Vec::with_capacity(file.servers.len());
        for s in file.servers {
            let token = self.secrets.get(&s.id)?;
            servers.push(SavedServer {
                id: s.id,
                name: s.name,
                url: s.url,
                token,
            });
        }
        let state = ServersState {
            servers,
            current_id: file.current_id,
        };
        self.remember(&state);
        Ok(state)
    }

    /// Replaces the list: tokens to [`Secrets`], the rest to `servers.json`.
    /// Tokens of servers no longer listed are deleted.
    pub fn save(&self, state: &ServersState) -> Result<(), StoreError> {
        check(state)?;
        let last = self
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let last = match last {
            Some(l) => l,
            None => self.load()?,
        };
        let token_of = |id: &str| -> Option<&str> {
            last.servers
                .iter()
                .find(|s| s.id == id)
                .and_then(|s| s.token.as_deref())
        };
        for s in &state.servers {
            match (
                s.token.as_deref().filter(|t| !t.is_empty()),
                token_of(&s.id),
            ) {
                (Some(new), old) if old != Some(new) => {
                    self.secrets.set(&s.id, new)?;
                }
                (None, Some(_)) => self.secrets.delete(&s.id)?,
                _ => {}
            }
        }
        let kept: HashSet<&str> = state.servers.iter().map(|s| s.id.as_str()).collect();
        for s in &last.servers {
            if !kept.contains(s.id.as_str()) && s.token.is_some() {
                self.secrets.delete(&s.id)?;
            }
        }
        let file = ServersFile {
            version: VERSION,
            current_id: state.current_id.clone(),
            servers: state
                .servers
                .iter()
                .map(|s| FileServer {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    url: s.url.clone(),
                })
                .collect(),
        };
        write_private_json(&self.file, &file)?;
        self.remember(state);
        Ok(())
    }

    /// Whether `url` is in the saved list, as `servers.json` holds it now
    /// (tokens are not read).
    pub fn lists_url(&self, url: &str) -> Result<bool, StoreError> {
        let file: Option<ServersFile> = read_json(&self.file)?;
        Ok(file.is_some_and(|f| f.version == VERSION && f.servers.iter().any(|s| s.url == url)))
    }

    fn remember(&self, state: &ServersState) {
        let mut normal = state.clone();
        for s in &mut normal.servers {
            if s.token.as_deref() == Some("") {
                s.token = None;
            }
        }
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(normal);
    }
}

fn check(state: &ServersState) -> Result<(), StoreError> {
    let bad = |m: String| Err(StoreError::Invalid(m));
    if state.servers.len() > MAX_SERVERS {
        return bad(format!("more than {MAX_SERVERS} servers"));
    }
    let mut ids = HashSet::new();
    for s in &state.servers {
        if s.id.is_empty() || !ids.insert(s.id.as_str()) {
            return bad(format!("empty or repeated id {:?}", s.id));
        }
        let fields = [&s.id, &s.name, &s.url];
        if fields.iter().any(|f| f.len() > MAX_FIELD)
            || s.token.as_ref().is_some_and(|t| t.len() > MAX_FIELD)
        {
            return bad(format!("a field of {:?} is too long", s.id));
        }
        // The id names the token in the credential store; the URL and token
        // go to a connection.
        if [&s.id, &s.url]
            .iter()
            .chain(s.token.as_ref().iter())
            .any(|f| f.chars().any(char::is_control))
        {
            return bad(format!("{:?} has control characters", s.id));
        }
        if !usable_url(&s.url) {
            return bad(format!(
                "{:?} is not a server address this app reaches",
                s.url
            ));
        }
    }
    if let Some(current) = &state.current_id
        && !state.servers.iter().any(|s| &s.id == current)
    {
        return bad(format!("the current server {current:?} is not in the list"));
    }
    Ok(())
}

/// The addresses the app reaches: WebSocket (by the page), the local server
/// and ssh destinations (by the shell, which checks the destination again
/// when it connects).
pub fn usable_url(url: &str) -> bool {
    url == LOCAL_URL
        || ["ws://", "wss://", "ssh://"]
            .iter()
            .any(|p| url.len() > p.len() && url.starts_with(p))
}

/// "This computer" in the server list (`LOCAL_URL` in src/servers.ts).
pub const LOCAL_URL: &str = "local://this-computer";
