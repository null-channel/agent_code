//! The `openai` provider: the Responses API with streaming, function tools
//! and reasoning effort. See the crate README for the documentation pages
//! and date these shapes were taken from.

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

/// The default endpoint (paths are appended to it).
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

/// The OpenAI Responses API provider.
pub struct OpenAiProvider {
    client: reqwest::Client,
    base_url: String,
    headers: HeaderMap,
    settings: request::Settings,
}

impl std::fmt::Debug for OpenAiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiProvider")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl OpenAiProvider {
    pub fn new(cfg: &ProviderConfig, key: Option<ApiKey>) -> Result<Self, LlmError> {
        let mut headers = http::extra_headers(cfg)?;
        if let Some(key) = key {
            headers.insert(reqwest::header::AUTHORIZATION, http::bearer(&key)?);
        }
        Ok(Self {
            client: http::build_client(cfg)?,
            base_url: cfg
                .base_url
                .as_ref()
                .map_or_else(|| DEFAULT_BASE_URL.to_owned(), |u| u.as_str().to_owned()),
            headers,
            settings: request::Settings {
                store: cfg.options.store.unwrap_or(false),
                reasoning_summary: cfg
                    .options
                    .reasoning_summary
                    .clone()
                    .unwrap_or_else(|| "auto".to_owned()),
            },
        })
    }

    /// The JSON body `stream` would send. Makes no network call.
    pub fn request_body(&self, req: &ModelRequest) -> Result<String, LlmError> {
        request::build(req, &self.settings)
    }
}

/// List models from an OpenAI-style `GET /models`. Limits are not reported
/// there; take them from the catalog.
pub(crate) async fn list_models(
    client: &reqwest::Client,
    base_url: &str,
    headers: &HeaderMap,
) -> Result<Vec<ModelInfo>, LlmError> {
    let req = client
        .get(http::join(base_url, "models"))
        .headers(headers.clone());
    let text = http::send(req)
        .await?
        .text()
        .await
        .map_err(LlmError::network)?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| LlmError::Protocol(format!("models list is not JSON: {e}")))?;
    let data = v
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| LlmError::Protocol("models list has no data array".to_owned()))?;
    Ok(data
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .map(|id| ModelInfo {
            id: id.to_owned(),
            display_name: None,
            context_window: None,
            max_output_tokens: None,
        })
        .collect())
}

pub(crate) fn json_headers(base: &HeaderMap) -> HeaderMap {
    let mut h = base.clone();
    h.insert(
        reqwest::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    h.insert(
        reqwest::header::ACCEPT,
        HeaderValue::from_static("text/event-stream"),
    );
    h
}

#[async_trait]
impl ModelProvider for OpenAiProvider {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        list_models(&self.client, &self.base_url, &self.headers).await
    }

    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError> {
        let body = request::build(&req, &self.settings)?;
        let url = http::join(&self.base_url, "responses");
        tracing::debug!(model = %req.model, "openai: sending responses request");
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
