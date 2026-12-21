//! Only expose settings we can safely round-trip. Credentials stay in the daemon.
use ac_llm::{ApiKeySource, ProviderConfig, ProviderKind, ProviderOptions};
use ac_protocol::{DriverKind, ErrorObject};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::AgentDefinition;

pub(super) fn valid_id(id: &str) -> bool {
    id.len() <= 63
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub(super) fn check_model(model: &str) -> Result<(), ErrorObject> {
    if model.trim().is_empty()
        || model.trim() != model
        || model.len() > 512
        || model.chars().any(char::is_control)
    {
        return Err(ErrorObject::invalid_params(
            "Enter a model ID of up to 512 bytes.",
        ));
    }
    Ok(())
}

#[derive(Deserialize, Serialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Provider {
    pub id: String,
    base_url: String,
    auth: bool,
    stream_usage: bool,
    #[serde(default)]
    pub readonly: bool,
}

fn key(id: &str) -> ApiKeySource {
    ApiKeySource::Env(format!(
        "AGENTCODE_MODEL_KEY_{}",
        id.to_ascii_uppercase().replace('-', "_")
    ))
}

impl Provider {
    pub fn read(id: &str, value: &Value) -> Option<(Self, ProviderConfig)> {
        let cfg: ProviderConfig = value.clone().try_into().ok()?;
        if cfg.kind != ProviderKind::OpenAiCompatible {
            return None;
        }
        let mut data = Self {
            id: id.to_owned(),
            base_url: cfg.base_url.as_ref()?.to_string(),
            auth: cfg.api_key.is_some(),
            stream_usage: cfg.options.stream_usage.unwrap_or(true),
            readonly: false,
        };
        // Never offer a URL containing credentials, even for a file-only provider.
        let mut equivalent = data.config().ok()?;
        equivalent.options.stream_usage = cfg.options.stream_usage;
        equivalent.options.direct = cfg.options.direct;
        data.readonly = equivalent != cfg;
        Some((data, cfg))
    }

    pub fn config(&self) -> Result<ProviderConfig, ErrorObject> {
        if !valid_id(&self.id) {
            return Err(ErrorObject::invalid_params("Invalid provider ID."));
        }
        let bad_url = || {
            ErrorObject::invalid_params(
                "Enter an HTTP(S) API base URL without credentials, query or fragment.",
            )
        };
        if self.base_url.len() > 2048 || self.base_url.chars().any(char::is_control) {
            return Err(bad_url());
        }
        let cfg = ProviderConfig {
            kind: ProviderKind::OpenAiCompatible,
            base_url: Some(self.base_url.parse().map_err(|_| bad_url())?),
            api_key: self.auth.then(|| key(&self.id)),
            headers: Default::default(),
            options: ProviderOptions {
                stream_usage: Some(self.stream_usage),
                direct: Some(true),
                ..Default::default()
            },
        };
        let url = cfg.base_url.as_ref().ok_or_else(bad_url)?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(bad_url());
        }
        Ok(cfg)
    }

    pub fn check_auth(&self, cfg: &ProviderConfig) -> Result<(), ErrorObject> {
        if self.auth && cfg.api_key.as_ref().is_some_and(|k| k.load().is_err()) {
            return Err(ErrorObject::invalid_state(
                "The server could not load the configured API key. Check its environment or key file.",
            ));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Agent {
    pub id: String,
    name: String,
    pub provider: String,
    model: String,
    permission_mode: String,
    titles: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_model_calls: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<String>,
}

impl Agent {
    /// Leave advanced definitions (rules, effort, etc.) under file control.
    pub fn read(def: &AgentDefinition, kind: &DriverKind) -> Option<Self> {
        if def.driver != *kind
            || def.description.is_some()
            || def.default_config.effort.is_some()
            || def.settings.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "provider" | "titles" | "instructions" | "limits" | "tools"
                )
            })
        {
            return None;
        }
        let (provider, model) = def.default_config.model.as_ref()?.split_once('/')?;
        if def.settings.get("provider")?.as_str()? != provider {
            return None;
        }
        let limits = def.settings.get("limits");
        if let Some(limits) = limits
            && limits.as_object()?.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "context_tokens" | "max_model_calls" | "max_output_tokens"
                )
            })
        {
            return None;
        }
        let limit = |k| {
            limits
                .and_then(|l| l.get(k))
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let agent = Self {
            id: def.id.to_string(),
            name: def.name.clone(),
            provider: provider.to_owned(),
            model: model.to_owned(),
            permission_mode: def
                .default_config
                .permission_mode
                .as_ref()
                .map_or("ask", |m| m.as_str())
                .into(),
            titles: def
                .settings
                .get("titles")
                .map_or(Some(true), |t| t.as_bool())?,
            instructions: def
                .settings
                .get("instructions")
                .and_then(serde_json::Value::as_str)
                .map(String::from),
            context_tokens: limit("context_tokens"),
            max_output_tokens: limit("max_output_tokens"),
            max_model_calls: limit("max_model_calls"),
            tools: def
                .settings
                .get("tools")
                .map(|value| serde_json::from_value(value.clone()))
                .transpose()
                .ok()?,
            mcp: def
                .mcp_servers
                .iter()
                .map(|m| m.name().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        };
        agent.validate().ok()?;
        Some(agent)
    }

    pub fn validate(&self) -> Result<(), ErrorObject> {
        check_model(&self.model)?;
        if !valid_id(&self.id)
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
            || self.instructions.as_ref().is_some_and(|s| s.len() > 32768)
            || !matches!(
                self.permission_mode.as_str(),
                "ask" | "plan" | "accept_edits" | "full_access"
            )
        {
            return Err(ErrorObject::invalid_params(
                "Invalid agent ID, name, permission mode or instructions.",
            ));
        }
        if self
            .context_tokens
            .is_some_and(|v| !(1024..=16777216).contains(&v))
            || self
                .max_output_tokens
                .is_some_and(|v| !(1..=1048576).contains(&v))
            || self
                .max_model_calls
                .is_some_and(|v| !(1..=1000).contains(&v))
        {
            return Err(ErrorObject::invalid_params(
                "Agent token or call limits are out of range.",
            ));
        }
        Ok(())
    }

    pub fn table(&self, kind: &DriverKind) -> Table {
        let mut table = Table::new();
        for (key, val) in [
            ("name", self.name.as_str()),
            ("driver", kind.as_str()),
            ("provider", &self.provider),
            ("permission_mode", &self.permission_mode),
        ] {
            table.insert(key.into(), Value::from(val));
        }
        table.insert(
            "model".into(),
            Value::from(format!("{}/{}", self.provider, self.model)),
        );
        table.insert("titles".into(), Value::Boolean(self.titles));
        if let Some(tools) = &self.tools {
            table.insert("tools".into(), Value::from(tools.clone()));
        }
        if !self.mcp.is_empty() {
            table.insert("mcp".into(), Value::from(self.mcp.clone()));
        }
        if let Some(s) = &self.instructions {
            table.insert("instructions".into(), Value::from(s.clone()));
        }
        let mut limits = Table::new();
        for (key, value) in [
            ("context_tokens", self.context_tokens),
            ("max_output_tokens", self.max_output_tokens),
            ("max_model_calls", self.max_model_calls),
        ] {
            if let Some(n) = value {
                limits.insert(key.into(), Value::Integer(i64::from(n)));
            }
        }
        if !limits.is_empty() {
            table.insert("limits".into(), Value::Table(limits));
        }
        table
    }
}
