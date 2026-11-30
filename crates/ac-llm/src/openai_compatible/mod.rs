//! The `openai_compatible` provider: Chat Completions streaming with tool
//! calls against a configurable base URL (Ollama, llama.cpp, vLLM,
//! OpenRouter and similar).

mod request;
mod stream;

use async_trait::async_trait;
use reqwest::header::HeaderMap;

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
        let base_url = cfg
            .base_url
            .as_ref()
            .ok_or_else(|| LlmError::Config("openai_compatible needs base_url".to_owned()))?
            .as_str()
            .to_owned();
        let mut headers = http::extra_headers(cfg)?;
        if let Some(key) = key {
            headers.insert(reqwest::header::AUTHORIZATION, http::bearer(&key)?);
        }
        Ok(Self {
            client: http::build_client(cfg)?,
            base_url,
            headers,
            settings: request::Settings {
                stream_usage: cfg.options.stream_usage.unwrap_or(true),
            },
        })
    }

    /// The JSON body `stream` would send. Makes no network call.
    pub fn request_body(&self, req: &ModelRequest) -> Result<String, LlmError> {
        request::build(req, self.settings)
    }
}

#[async_trait]
impl ModelProvider for ChatCompletionsProvider {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        list_models(&self.client, &self.base_url, &self.headers).await
    }

    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError> {
        let body = request::build(&req, self.settings)?;
        let url = http::join(&self.base_url, "chat/completions");
        tracing::debug!(model = %req.model, "openai_compatible: sending chat request");
        let resp = http::send(
            self.client
                .post(url)
                .headers(json_headers(&self.headers))
                .body(body),
        )
        .await?;
        Ok(http::sse_stream(resp, stream::Parser::default()))
    }
}
