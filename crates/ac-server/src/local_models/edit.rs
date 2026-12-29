//! Apply a single, revision-checked edit while preserving unrelated TOML.
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use super::ProviderConfigs;
use ac_protocol::ErrorObject;
use serde::Deserialize;
use toml::Table;
use toml_edit::DocumentMut;

use super::cloud::{Cloud, clean_key};
use super::{Agent, LoadedConfig, Provider, Shared, State, invalid, provider_configs};

pub(super) enum Change {
    SetCloud(Cloud, bool, Option<String>),
    SaveProvider(Provider),
    SaveAgent(Agent),
    RemoveProvider(String),
    RemoveAgent(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    revision: String,
    provider: Option<Provider>,
    agent: Option<Agent>,
    id: Option<String>,
    enabled: Option<bool>,
    kind: Option<Cloud>,
    api_key: Option<String>,
}

pub(super) fn parse(
    method: &str,
    params: serde_json::Value,
) -> Result<(String, Change), ErrorObject> {
    let Request {
        revision,
        provider,
        agent,
        id,
        enabled,
        kind,
        api_key,
    } = serde_json::from_value(params).map_err(|_| invalid())?;
    let change = match (method, provider, agent, id, enabled, kind, api_key) {
        ("localModels/setCloud", None, None, None, Some(enabled), Some(kind), key)
            if enabled || key.is_none() =>
        {
            Change::SetCloud(kind, enabled, key)
        }
        ("localModels/setProvider", Some(p), None, None, None, None, None) => {
            Change::SaveProvider(p)
        }
        ("localModels/setAgent", None, Some(a), None, None, None, None) => Change::SaveAgent(a),
        ("localModels/removeProvider", None, None, Some(id), None, None, None) => {
            Change::RemoveProvider(id)
        }
        ("localModels/removeAgent", None, None, Some(id), None, None, None) => {
            Change::RemoveAgent(id)
        }
        _ => return Err(invalid()),
    };
    Ok((revision, change))
}

pub(super) struct Patch {
    section: &'static str,
    id: String,
    value: Option<Table>,
    new_key: Option<(Cloud, String)>,
    old_key: Option<PathBuf>,
}

impl Patch {
    pub fn provider_id(&self) -> Option<&str> {
        (self.section == "providers").then_some(self.id.as_str())
    }
}

impl State {
    pub(super) fn patch(
        &self,
        change: Change,
        shared: &Shared,
    ) -> Result<Option<Patch>, ErrorObject> {
        let patch = match change {
            Change::SetCloud(kind, true, api_key) => {
                let (id, old_key) = if let Some((id, old_key)) = self.managed_cloud(kind) {
                    if api_key.is_none() {
                        return Ok(None);
                    }
                    (id.to_owned(), old_key)
                } else {
                    let providers = self.provider_settings();
                    let id = (1..)
                        .map(|n| {
                            if n == 1 {
                                kind.id().into()
                            } else {
                                format!("{}-{n}", kind.id())
                            }
                        })
                        .find(|id: &String| !providers.is_some_and(|p| p.contains_key(id)))
                        .ok_or_else(invalid)?;
                    (id, None)
                };
                if api_key.is_none() && !kind.key_available() {
                    return Err(ErrorObject::invalid_state(
                        "Enter an API key or set the provider’s API key in the daemon environment.",
                    ));
                }
                Patch {
                    section: "providers",
                    id,
                    value: Some(kind.settings(None)?),
                    new_key: api_key.map(|key| (kind, key)),
                    old_key,
                }
            }
            Change::SetCloud(kind, false, _) => {
                let Some((id, old_key)) = self.managed_cloud(kind) else {
                    return Ok(None);
                };
                Patch {
                    old_key,
                    ..self.remove_provider(id.to_owned(), shared)?
                }
            }
            Change::SaveProvider(p) => {
                self.check_editable(&p.id, false)?;
                let cfg = p.config()?;
                p.check_auth(&cfg)?;
                let mut value = Table::try_from(&cfg).map_err(|_| invalid())?;
                value.remove("headers");
                Patch {
                    section: "providers",
                    id: p.id,
                    value: Some(value),
                    new_key: None,
                    old_key: None,
                }
            }
            Change::RemoveProvider(id) => {
                self.check_editable(&id, true)?;
                self.remove_provider(id, shared)?
            }
            Change::SaveAgent(a) => {
                a.validate()?;
                if self.reserved.contains(&a.id) {
                    return Err(ErrorObject::conflict("That agent ID is already in use."));
                }
                if !self.providers().any(|(p, _)| p.id == a.provider) {
                    return Err(ErrorObject::invalid_params(
                        "Choose a configured model server.",
                    ));
                }
                if a.tools.as_ref().is_some_and(|names| {
                    names.len() > self.tools.len()
                        || names.iter().any(|name| !self.tools.contains(name))
                }) || a.mcp.len() > self.config.mcp_servers.len()
                    || a.mcp
                        .iter()
                        .any(|name| !self.config.mcp_servers.contains_key(name))
                    || a.mcp
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != a.mcp.len()
                {
                    return Err(ErrorObject::invalid_params(
                        "Choose valid tools and configured MCP servers.",
                    ));
                }
                let value = a.table(&self.kind);
                Patch {
                    section: "agents",
                    id: a.id,
                    value: Some(value),
                    new_key: None,
                    old_key: None,
                }
            }
            Change::RemoveAgent(id) => {
                if !self.agents().any(|a| a.id == id) {
                    return Err(ErrorObject::not_found(&id));
                }
                Patch {
                    section: "agents",
                    id,
                    value: None,
                    new_key: None,
                    old_key: None,
                }
            }
        };
        Ok(Some(patch))
    }

    fn remove_provider(&self, id: String, shared: &Shared) -> Result<Patch, ErrorObject> {
        let uses = |m: &str| m.split_once('/').is_some_and(|(p, _)| p == id);
        if shared.agents.all().iter().any(|entry| {
            entry.def.driver == self.kind
                && (entry
                    .def
                    .settings
                    .get("provider")
                    .and_then(serde_json::Value::as_str)
                    == Some(id.as_str())
                    || entry.def.default_config.model.as_deref().is_some_and(uses)
                    || ["model", "title_model"].iter().any(|key| {
                        entry
                            .def
                            .settings
                            .get(*key)
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(uses)
                    }))
        }) || self
            .config
            .agent_files
            .iter()
            .any(|f| f.config.model.as_deref().is_some_and(uses))
            || self
                .config
                .other
                .get("drivers")
                .and_then(|d| d.get(self.kind.as_str()))
                .and_then(|d| d.get("model"))
                .and_then(toml::Value::as_str)
                .is_some_and(uses)
        {
            return Err(ErrorObject::conflict(
                "Change or remove agents using this model server first.",
            ));
        }
        Ok(Patch {
            section: "providers",
            id,
            value: None,
            new_key: None,
            old_key: None,
        })
    }

    fn check_editable(&self, id: &str, removing: bool) -> Result<(), ErrorObject> {
        let configured = self
            .config
            .other
            .get("providers")
            .and_then(|v| v.get(id))
            .is_some();
        if configured && !self.providers().any(|(p, _)| p.id == id && !p.readonly) {
            return Err(ErrorObject::conflict(
                "This provider is managed in config.toml.",
            ));
        }
        if !configured && removing {
            return Err(ErrorObject::not_found(id));
        }
        Ok(())
    }
}

pub(super) fn stale() -> ErrorObject {
    ErrorObject::conflict("Model settings changed. Reload Settings before trying again.")
}

fn failure() -> ErrorObject {
    ErrorObject::invalid_state("Cannot save model settings in config.toml.")
}

fn read(path: &Path) -> Result<String, ErrorObject> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => fs::read_to_string(path).map_err(|_| failure()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        _ => Err(ErrorObject::invalid_state(
            "config.toml must be a regular file.",
        )),
    }
}

pub(super) fn save(
    old: LoadedConfig,
    mut patch: Patch,
) -> Result<(LoadedConfig, Option<ProviderConfigs>), ErrorObject> {
    let path = old.paths.config_file();
    let text = read(&path)?;
    let current = crate::config::load(old.paths.clone()).map_err(|_| failure())?;
    if current.other.get("providers") != old.other.get("providers")
        || current.other.get("drivers") != old.other.get("drivers")
        || current.mcp_servers != old.mcp_servers
        || current.config_agents != old.config_agents
        || current.agent_files != old.agent_files
    {
        return Err(ErrorObject::conflict(
            "Providers, agents or MCP servers changed in config.toml or agent files. Restart the server before editing.",
        ));
    }
    let dir = &old.paths.config_dir;
    let mut key_file = if let Some((kind, key)) = patch.new_key {
        let file = kind.write_key(dir, &key)?;
        patch.value = Some(kind.settings(Some(file.path()))?);
        Some(file.into_temp_path())
    } else {
        None
    };
    let mut doc: DocumentMut = text.parse().map_err(|_| failure())?;
    let section = doc
        .as_table_mut()
        .entry(patch.section)
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .ok_or_else(failure)?;
    if let Some(value) = patch.value {
        let encoded = toml::to_string(&value).map_err(|_| invalid())?;
        let replacement: DocumentMut = encoded.parse().map_err(|_| invalid())?;
        // Parsed table positions refer to the small replacement document.
        // Keep child tables with their parent instead of interleaving them
        // with unrelated sections in the user's existing document.
        let mut table = replacement.into_table();
        let position = section
            .get(&patch.id)
            .and_then(toml_edit::Item::as_table)
            .and_then(toml_edit::Table::position)
            .unwrap_or(isize::MAX);
        table.set_position(Some(position));
        for (_, item) in table.iter_mut() {
            if let Some(nested) = item.as_table_mut() {
                nested.set_position(Some(position));
            }
        }
        section.insert(&patch.id, toml_edit::Item::Table(table));
    } else if section.remove(&patch.id).is_none() {
        return Err(stale());
    }
    let output = doc.to_string();
    let parsed = toml::from_str(&output).map_err(|_| invalid())?;
    let next = crate::config::file::from_table(old.paths.clone(), parsed).map_err(|_| invalid())?;
    let providers =
        (patch.section == "providers").then(|| provider_configs(&next, &mut Vec::new()));
    fs::create_dir_all(dir).map_err(|_| failure())?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| failure())?;
    file.write_all(output.as_bytes())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| failure())?;
    if read(&path)? != text {
        return Err(stale());
    }
    file.persist(path).map_err(|_| failure())?;
    if let Some(file) = &mut key_file {
        file.disable_cleanup(true);
    }
    if let Some(key) = patch.old_key
        && read(&old.paths.config_file()).is_ok_and(|current| current == output)
        && let Ok(value) = toml::from_str::<toml::Value>(&output)
    {
        clean_key(&key, &value);
    }
    Ok((next, providers))
}
