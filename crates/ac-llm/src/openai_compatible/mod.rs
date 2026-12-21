//! The `openai_compatible` provider: Chat Completions streaming with tool
//! calls against a configurable base URL (Ollama, llama.cpp, vLLM,
//! OpenRouter and similar).

mod probe;
mod request;
mod stream;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue};
use url::Url;

pub use probe::{CompatibleReport, test_compatible};

use crate::config::ProviderConfig;
use crate::error::LlmError;
use crate::events::ModelStream;
use crate::http;
use crate::openai::{json_headers, list_models};
use crate::provider::ModelProvider;
use crate::secret::ApiKey;
use crate::types::{ModelInfo, ModelRequest};

/// A Chat Completions provider.
pub struct ChatCompletionsProvider {
    direct: bool,
    client: reqwest::Client,
    base_url: String,
    headers: HeaderMap,
    settings: request::Settings,
}

impl std::fmt::Debug for ChatCompletionsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatCompletionsProvider")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl ChatCompletionsProvider {
    /// `cfg.base_url` is required, for example `http://127.0.0.1:11434/v1`.
    pub fn new(cfg: &ProviderConfig, key: Option<ApiKey>) -> Result<Self, LlmError> {
        Self::with_base(cfg, key, base_url(cfg)?)
    }

    fn with_base(cfg: &ProviderConfig, key: Option<ApiKey>, base: &Url) -> Result<Self, LlmError> {
        let mut headers = http::extra_headers(cfg)?;
        if let Some(key) = key {
            headers.insert(reqwest::header::AUTHORIZATION, http::bearer(&key)?);
        }
        Ok(Self {
            direct: cfg.options.direct == Some(true),
            client: http::build_client(cfg)?,
            base_url: base.as_str().to_owned(),
            headers,
            settings: request::Settings {
                stream_usage: cfg.options.stream_usage.unwrap_or(true),
            },
        })
    }

    fn chat_request(
        &self,
        req: &ModelRequest,
        streaming: bool,
    ) -> Result<reqwest::RequestBuilder, LlmError> {
        let body = request::build(req, self.settings, streaming)?;
        let url = http::join(&self.base_url, "chat/completions");
        let mut headers = json_headers(&self.headers);
        if !streaming {
            headers.insert(
                reqwest::header::ACCEPT,
                HeaderValue::from_static("application/json"),
            );
        }
        Ok(self.client.post(url).headers(headers).body(body))
    }

    /// The JSON body `stream` would send. Makes no network call.
    pub fn request_body(&self, req: &ModelRequest) -> Result<String, LlmError> {
        request::build(req, self.settings, true)
    }
}

fn base_url(cfg: &ProviderConfig) -> Result<&Url, LlmError> {
    let base = cfg
        .base_url
        .as_ref()
        .ok_or_else(|| LlmError::Config("openai_compatible needs base_url".to_owned()))?;
    if !matches!(base.scheme(), "http" | "https")
        || !base.has_host()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(LlmError::Config(
            "compatible base_url must be an HTTP(S) URL without credentials, a query, or a fragment"
                .to_owned(),
        ));
    }
    Ok(base)
}

#[async_trait]
impl ModelProvider for ChatCompletionsProvider {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        if self.direct {
            probe::bounded_models(self).await
        } else {
            list_models(&self.client, &self.base_url, &self.headers).await
        }
    }

    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError> {
        let request = self.chat_request(&req, true)?;
        tracing::debug!(model = %req.model, "openai_compatible: sending chat request");
        let response = if self.direct {
            http::send_status_only(request).await?
        } else {
            http::send(request).await?
        };
        let parser = stream::Parser::new(self.direct);
        Ok(http::sse_stream(response, parser))
    }
}
