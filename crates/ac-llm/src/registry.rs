//! Resolves `provider/model` ids to configured providers.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::anthropic::AnthropicProvider;
use crate::config::{ModelId, ProviderConfig, ProviderKind};
use crate::error::LlmError;
use crate::openai::OpenAiProvider;
use crate::openai_compatible::ChatCompletionsProvider;
use crate::provider::ModelProvider;

/// Build a provider from its config, reading the API key now.
pub fn build_provider(cfg: &ProviderConfig) -> Result<Arc<dyn ModelProvider>, LlmError> {
    let key = cfg
        .api_key
        .as_ref()
        .map(|s| s.load())
        .transpose()
        .map_err(|e| LlmError::Config(e.to_string()))?;
    Ok(match cfg.kind {
        ProviderKind::Anthropic => Arc::new(AnthropicProvider::new(cfg, key)?),
        ProviderKind::OpenAi => Arc::new(OpenAiProvider::new(cfg, key)?),
        ProviderKind::OpenAiCompatible => Arc::new(ChatCompletionsProvider::new(cfg, key)?),
    })
}

/// A resolved model id.
#[derive(Clone)]
pub struct Resolved {
    pub provider: Arc<dyn ModelProvider>,
    pub kind: ProviderKind,
    /// The model part of the id, to put in [`crate::ModelRequest::model`].
    pub model: String,
}

impl std::fmt::Debug for Resolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolved")
            .field("kind", &self.kind)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// Configured providers by name.
#[derive(Default, Clone)]
pub struct Registry {
    providers: BTreeMap<String, (ProviderKind, Arc<dyn ModelProvider>)>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.providers.iter().map(|(k, (kind, _))| (k, kind)))
            .finish()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build every configured provider. Fails on the first provider whose
    /// key cannot be read or whose config is invalid.
    pub fn from_config(cfgs: &BTreeMap<String, ProviderConfig>) -> Result<Self, LlmError> {
        let mut r = Self::new();
        for (name, cfg) in cfgs {
            if name.is_empty() || name.contains('/') {
                return Err(LlmError::Config(format!(
                    "provider name {name:?} must be non-empty and contain no '/'"
                )));
            }
            let p = build_provider(cfg)
                .map_err(|e| LlmError::Config(format!("provider {name}: {e}")))?;
            r.insert(name.clone(), cfg.kind, p);
        }
        Ok(r)
    }

    /// Register a provider under `name`, replacing any previous one.
    pub fn insert(&mut self, name: String, kind: ProviderKind, provider: Arc<dyn ModelProvider>) {
        self.providers.insert(name, (kind, provider));
    }

    /// The configured provider names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.providers.keys().map(String::as_str)
    }

    /// The provider configured under `name`, for calls that name no model
    /// (such as listing the provider's models).
    pub fn provider(&self, name: &str) -> Option<Arc<dyn ModelProvider>> {
        self.providers.get(name).map(|(_, p)| Arc::clone(p))
    }

    /// The kind of the provider configured under `name`.
    pub fn kind(&self, name: &str) -> Option<ProviderKind> {
        self.providers.get(name).map(|(k, _)| *k)
    }

    /// Resolve `provider/model`.
    pub fn resolve(&self, id: &str) -> Result<Resolved, LlmError> {
        let id = ModelId::parse(id)?;
        let (kind, provider) = self.providers.get(&id.provider).ok_or_else(|| {
            LlmError::Config(format!("no provider named {:?} is configured", id.provider))
        })?;
        Ok(Resolved {
            provider: Arc::clone(provider),
            kind: *kind,
            model: id.model,
        })
    }

    /// The catalog key for a model id: the provider's vendor plus the model
    /// (`work/claude-opus-5-5` on an `anthropic` provider gives
    /// `anthropic/claude-opus-5-5`). For OpenAI-compatible servers the model
    /// part is used as is, so `router/openai/gpt-x` maps to `openai/gpt-x`.
    pub fn catalog_key(&self, id: &str) -> Option<String> {
        let id = ModelId::parse(id).ok()?;
        let (kind, _) = self.providers.get(&id.provider)?;
        match kind.catalog_vendor() {
            Some(v) => Some(format!("{v}/{}", id.model)),
            None => id.model.contains('/').then_some(id.model),
        }
    }
}
