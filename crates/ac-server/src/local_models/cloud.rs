//! Cloud provider settings and daemon-local credential files.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use ac_llm::{ApiKeySource, ProviderConfig, ProviderKind};
use ac_protocol::ErrorObject;
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::NamedTempFile;
use toml::{Table, Value as Toml};

use super::State;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Cloud {
    OpenAi,
    Anthropic,
}

impl Cloud {
    const ALL: [Self; 2] = [Self::OpenAi, Self::Anthropic];

    pub fn id(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    fn kind(self) -> ProviderKind {
        match self {
            Self::OpenAi => ProviderKind::OpenAi,
            Self::Anthropic => ProviderKind::Anthropic,
        }
    }

    fn env(self) -> &'static str {
        match self {
            Self::OpenAi => "OPENAI_API_KEY",
            Self::Anthropic => "ANTHROPIC_API_KEY",
        }
    }

    fn key_prefix(self) -> String {
        format!(".agentcode-settings-{}-", self.id())
    }

    pub fn key_available(self) -> bool {
        ApiKeySource::Env(self.env().into()).load().is_ok()
    }

    pub fn settings(self, key_path: Option<&Path>) -> Result<Table, ErrorObject> {
        let (source, value) = match key_path {
            None => ("env", self.env()),
            Some(path) => ("file", path.to_str().ok_or_else(credential_failure)?),
        };
        Ok(Table::from_iter([
            ("kind".into(), Toml::from(self.id())),
            (
                "api_key".into(),
                Toml::Table(Table::from_iter([(source.into(), Toml::from(value))])),
            ),
        ]))
    }

    pub fn managed_key(self, path: &Path, dir: &Path) -> bool {
        let Ok(dir) = fs::canonicalize(dir) else {
            return false;
        };
        path.parent() == Some(dir.as_path())
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.strip_prefix(&self.key_prefix()).is_some_and(|suffix| {
                        suffix.len() == 16 && suffix.bytes().all(|ch| ch.is_ascii_alphanumeric())
                    })
                })
    }

    pub fn write_key(self, dir: &Path, key: &str) -> Result<NamedTempFile, ErrorObject> {
        let key = key.trim();
        if key.is_empty() || key.len() > 4096 || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(ErrorObject::invalid_params("Enter a valid API key."));
        }

        fs::create_dir_all(dir).map_err(|_| credential_failure())?;
        let dir = dir.canonicalize().map_err(|_| credential_failure())?;
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o600));
        }

        let mut file = builder
            .prefix(&self.key_prefix())
            .rand_bytes(16)
            .tempfile_in(dir)
            .map_err(|_| credential_failure())?;
        file.write_all(key.as_bytes())
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| credential_failure())?;
        Ok(file)
    }
}

impl State {
    pub fn managed_cloud(&self, kind: Cloud) -> Option<(&str, Option<PathBuf>)> {
        self.provider_settings()?.iter().find_map(|(id, value)| {
            if !super::settings::valid_id(id) {
                return None;
            }
            let config: ProviderConfig = value.clone().try_into().ok()?;
            let path = match config.api_key? {
                ApiKeySource::Env(var) if var == kind.env() => None,
                ApiKeySource::File(path)
                    if kind.managed_key(&path, &self.config.paths.config_dir) =>
                {
                    Some(path)
                }
                _ => return None,
            };
            let expected = Toml::Table(kind.settings(path.as_deref()).ok()?);
            (*value == expected).then_some((id.as_str(), path))
        })
    }

    pub fn cloud_snapshot(&self) -> Value {
        let kinds = Cloud::ALL.map(|kind| {
            let configured = self
                .provider_settings()
                .into_iter()
                .flatten()
                .filter_map(|(id, value)| {
                    let config: ProviderConfig = value.clone().try_into().ok()?;
                    (config.kind == kind.kind()).then_some(id)
                })
                .collect::<Vec<_>>();
            json!({
                "kind": kind.id(),
                "configured": configured,
                "managed": self.managed_cloud(kind).map(|(id, _)| id),
                "key_available": kind.key_available(),
            })
        });
        Value::Array(kinds.into())
    }
}

fn credential_failure() -> ErrorObject {
    ErrorObject::invalid_state("Cannot save the API key in the daemon configuration directory.")
}

/// Leave a key in place if any remaining config entry refers to it.
pub(super) fn clean_key(path: &Path, value: &Toml) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_file() && !references(path, value) {
        let _ = fs::remove_file(path);
    }
}

fn references(path: &Path, value: &Toml) -> bool {
    match value {
        Toml::Array(array) => array.iter().any(|value| references(path, value)),
        Toml::Table(table) => table.iter().any(|(key, value)| {
            (key == "file"
                && value.as_str().is_some_and(|file| {
                    Path::new(file) == path
                        || fs::canonicalize(file).is_ok_and(|resolved| resolved == path)
                }))
                || references(path, value)
        }),
        _ => false,
    }
}
