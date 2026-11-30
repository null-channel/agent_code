//! The `anthropic` provider: the Messages API over HTTP with SSE streaming.
//!
//! Request and event shapes follow the `claude-api` skill reference
//! (`curl/examples.md`, `shared/tool-use-concepts.md`,
//! `shared/prompt-caching.md`, `shared/error-codes.md`, `shared/models.md`,
//! `shared/model-migration.md`) and the platform.claude.com streaming,
//! create-message and list-models pages.

mod request;
mod stream;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::Value;

use crate::config::ProviderConfig;
use crate::error::LlmError;
use crate::events::ModelStream;
use crate::http;
use crate::provider::ModelProvider;
use crate::secret::ApiKey;
use crate::types::{ModelInfo, ModelRequest};

pub use request::{FALLBACK_BETA, FALLBACK_MODELS};

/// The default endpoint.
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// The `anthropic-version` header value.
pub const API_VERSION: &str = "2026-10-21";

/// The Anthropic Messages API provider.
pub struct AnthropicProvider {
    client: reqwest::Client,
    base_url: String,
    headers: HeaderMap,
    settings: request::Settings,
}

impl std::fmt::Debug for AnthropicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl AnthropicProvider {
    pub fn new(cfg: &ProviderConfig, key: Option<ApiKey>) -> Result<Self, LlmError> {
        let mut headers = http::extra_headers(cfg)?;
        if let Some(key) = key {
            headers.insert("x-api-key", http::secret_header(key.expose())?);
        }
        headers.insert("anthropic-version", HeaderValue::from_static(API_VERSION));
        let o = &cfg.options;
        Ok(Self {
            client: http::build_client(cfg)?,
            base_url: cfg
                .base_url
                .as_ref()
                .map_or_else(|| DEFAULT_BASE_URL.to_owned(), |u| u.as_str().to_owned()),
            headers,
            settings: request::Settings {
                refusal_fallback: o.refusal_fallback.unwrap_or(true),
                thinking_display: o.thinking_display.unwrap_or_default(),
                eager_input_streaming: o.eager_input_streaming.unwrap_or(true),
            },
        })
    }

    /// The JSON body and beta header values `stream` would send. Exposed
    /// for inspection and tests; makes no network call.
    pub fn request_body(
        &self,
        req: &ModelRequest,
    ) -> Result<(String, Vec<&'static str>), LlmError> {
        let b = request::build(req, self.settings)?;
        Ok((b.body, b.betas))
    }
}

#[async_trait]
impl ModelProvider for AnthropicProvider {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let url = http::join(&self.base_url, "v1/models");
        let mut out = Vec::new();
        let mut after: Option<String> = None;
        // Bounded pagination; 1000 per page is the documented maximum.
        for _ in 0..50 {
            let mut page_url = url::Url::parse(&url)
                .map_err(|e| LlmError::Config(format!("invalid base URL: {e}")))?;
            page_url.query_pairs_mut().append_pair("limit", "1000");
            if let Some(a) = &after {
                page_url.query_pairs_mut().append_pair("after_id", a);
            }
            let req = self.client.get(page_url).headers(self.headers.clone());
            let resp = http::send(req).await?;
            let text = resp.text().await.map_err(LlmError::network)?;
            let page: Value = serde_json::from_str(&text)
                .map_err(|e| LlmError::Protocol(format!("models list is not JSON: {e}")))?;
            let data = page
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| LlmError::Protocol("models list has no data array".to_owned()))?;
            for m in data {
                let Some(id) = m.get("id").and_then(Value::as_str) else {
                    continue;
                };
                out.push(ModelInfo {
                    id: id.to_owned(),
                    display_name: m
                        .get("display_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    context_window: m.get("max_input_tokens").and_then(Value::as_u64),
                    max_output_tokens: m.get("max_tokens").and_then(Value::as_u64),
                });
            }
            let more = page
                .get("has_more")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            after = page
                .get("last_id")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if !more || after.is_none() {
                break;
            }
        }
        Ok(out)
    }

    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError> {
        let built = request::build(&req, self.settings)?;
        let mut headers = self.headers.clone();
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        if !built.betas.is_empty() {
            let v = HeaderValue::from_str(&built.betas.join(","))
                .map_err(|_| LlmError::Config("invalid beta header".to_owned()))?;
            headers.insert("anthropic-beta", v);
        }
        let url = http::join(&self.base_url, "v1/messages");
        tracing::debug!(model = %req.model, "anthropic: sending messages request");
        let resp = http::send(self.client.post(url).headers(headers).body(built.body)).await?;
        Ok(http::sse_stream(resp, stream::Parser::default()))
    }
}
