//! Provider configuration (deserialised from TOML) and `provider/model` ids.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::LlmError;
use crate::secret::ApiKeySource;

/// Which wire API a provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Anthropic Messages API.
    Anthropic,
    /// OpenAI Responses API.
    #[serde(rename = "openai")]
    OpenAi,
    /// Any server speaking OpenAI-style Chat Completions.
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
}

impl ProviderKind {
    /// The vendor prefix used for keys in the model catalog, if any.
    pub fn catalog_vendor(self) -> Option<&'static str> {
        match self {
            ProviderKind::Anthropic => Some("anthropic"),
            ProviderKind::OpenAi => Some("openai"),
            ProviderKind::OpenAiCompatible => None,
        }
    }
}

/// How Anthropic thinking text is returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingDisplay {
    /// Readable reasoning summaries (the default here).
    #[default]
    Summarized,
    /// Thinking blocks arrive with empty text.
    Omitted,
}

/// Provider-specific options. Each applies to the kinds named in its doc;
/// others ignore it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderOptions {
    /// anthropic: send the server-side refusal fallback
    /// (`fallbacks: "default"`) for the models it applies to. Default true.
    pub refusal_fallback: Option<bool>,
    /// anthropic: how thinking is displayed. Default `summarized`.
    pub thinking_display: Option<ThinkingDisplay>,
    /// anthropic: set `eager_input_streaming` on client tools. Default true;
    /// turn off for proxies that reject the field.
    pub eager_input_streaming: Option<bool>,
    /// openai: reasoning summary mode (`auto`, `concise`, `detailed`).
    /// Default `auto`.
    pub reasoning_summary: Option<String>,
    /// openai: ask the provider to store responses. Default false (history
    /// is replayed in full, reasoning travels encrypted).
    pub store: Option<bool>,
    /// openai_compatible: request a usage chunk with
    /// `stream_options.include_usage`. Default true.
    pub stream_usage: Option<bool>,
    /// openai_compatible: bypass system proxies for this endpoint.
    pub direct: Option<bool>,
    /// All kinds: connect timeout in seconds. Default 30.
    pub connect_timeout_secs: Option<u64>,
}

/// One configured provider.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    /// Overrides the kind's default endpoint. Required for
    /// `openai_compatible`.
    #[serde(default)]
    pub base_url: Option<Url>,
    /// Where the key comes from. `None` sends no auth header (local servers).
    #[serde(default)]
    pub api_key: Option<ApiKeySource>,
    /// Extra headers sent with every request. Values are treated as secret.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub options: ProviderOptions,
}

impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let header_names: Vec<&str> = self.headers.keys().map(String::as_str).collect();
        f.debug_struct("ProviderConfig")
            .field("kind", &self.kind)
            .field("base_url", &self.base_url.as_ref().map(Url::as_str))
            .field("api_key", &self.api_key)
            .field("headers", &header_names)
            .field("options", &self.options)
            .finish()
    }
}

/// A model id written `provider/model`, for example
/// `anthropic/claude-opus-5-5`. The model part may itself contain `/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModelId {
    pub provider: String,
    pub model: String,
}

impl ModelId {
    pub fn parse(s: &str) -> Result<Self, LlmError> {
        match s.split_once('/') {
            Some((p, m)) if !p.trim().is_empty() && !m.trim().is_empty() && p.trim() == p => {
                Ok(Self {
                    provider: p.to_owned(),
                    model: m.to_owned(),
                })
            }
            _ => Err(LlmError::Config(format!(
                "model id {s:?} must be written provider/model"
            ))),
        }
    }
}

impl std::fmt::Display for ModelId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.provider, self.model)
    }
}

impl std::str::FromStr for ModelId {
    type Err = LlmError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_model_ids() {
        let id = ModelId::parse("anthropic/claude-opus-5-5").unwrap();
        assert_eq!(id.provider, "anthropic");
        assert_eq!(id.model, "claude-opus-5-5");
        let id = ModelId::parse("router/meta/llama-4").unwrap();
        assert_eq!(id.model, "meta/llama-4");
        assert_eq!(id.to_string(), "router/meta/llama-4");
        for bad in ["", "anthropic", "/x", "anthropic/", " a/x"] {
            assert!(ModelId::parse(bad).is_err(), "{bad:?}");
        }
    }
}
