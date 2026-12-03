//! `web_fetch`: GET a URL, with size and time caps; HTML is reduced to text.
//!
//! Every URL, including each redirect target, is a separate permission ask
//! with the URL as the resource.

use std::sync::OnceLock;
use std::time::Duration;

use ac_protocol::model::{ToolContent, ToolKind};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::parse;
use crate::context::{Action, Permission, PermissionAsk, ToolContext};
use crate::paths::denial_text;
use crate::result::{ToolOutcome, ToolResult};
use crate::tool::{Tool, ToolSpec};

/// Settings for the `web_fetch` tool.
#[derive(Debug, Clone)]
pub struct WebFetchConfig {
    /// Time allowed for the whole request, body included.
    pub timeout: Duration,
    /// Most body bytes read; the rest is dropped and the result marked
    /// shortened.
    pub max_bytes: usize,
    /// Most redirects followed.
    pub max_redirects: usize,
    /// Use the proxy named in the environment (`HTTPS_PROXY` and friends).
    pub use_system_proxy: bool,
}

impl Default for WebFetchConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            max_bytes: 5 * 1024 * 1024,
            max_redirects: 5,
            use_system_proxy: true,
        }
    }
}

/// The `web_fetch` tool.
#[derive(Debug, Default)]
pub struct WebFetchTool {
    config: WebFetchConfig,
    client: OnceLock<Result<reqwest::Client, String>>,
}

impl WebFetchTool {
    /// A `web_fetch` tool with the given settings.
    pub fn new(config: WebFetchConfig) -> Self {
        Self {
            config,
            client: OnceLock::new(),
        }
    }

    fn client(&self) -> Result<&reqwest::Client, String> {
        self.client
            .get_or_init(|| {
                let mut b = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(self.config.timeout)
                    .user_agent(concat!("agentcode/", env!("CARGO_PKG_VERSION")));
                if !self.config.use_system_proxy {
                    b = b.no_proxy();
                }
                b.build().map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[derive(Deserialize)]
struct Input {
    url: String,
}

/// A fetched body.
struct Body {
    url: Url,
    status: u16,
    content_type: String,
    bytes: Vec<u8>,
    truncated: bool,
}

#[async_trait]
impl Tool for WebFetchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "web_fetch".to_owned(),
            description: format!(
                "Fetch a URL with HTTP GET and return its content as text. HTML is converted \
                 to plain text. At most {} bytes are read and the request times out after \
                 {} seconds.",
                self.config.max_bytes,
                self.config.timeout.as_secs()
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "minLength": 1, "description": "An http or https URL."}
                },
                "required": ["url"],
                "additionalProperties": false
            }),
            kind: ToolKind::Fetch,
            read_only: true,
        }
    }

    fn title(&self, input: &Value) -> Option<String> {
        input
            .get("url")
            .and_then(Value::as_str)
            .map(|u| format!("Fetch {u}"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let url = match Url::parse(&input.url) {
            Ok(u) if matches!(u.scheme(), "http" | "https") => u,
            Ok(u) => {
                return ToolResult::error(format!(
                    "Only http and https URLs can be fetched, not `{}`.",
                    u.scheme()
                ));
            }
            Err(e) => return ToolResult::error(format!("Invalid URL: {e}")),
        };
        let cancel = cx.cancellation();
        let body = tokio::select! {
            b = self.fetch(url, cx) => b,
            () = cancel.cancelled() => return ToolResult::cancelled(),
        };
        let body = match body {
            Ok(b) => b,
            Err(r) => return r,
        };
        render(body)
    }
}

impl WebFetchTool {
    async fn fetch(&self, mut url: Url, cx: &dyn ToolContext) -> Result<Body, ToolResult> {
        let client = self
            .client()
            .map_err(|e| ToolResult::error(format!("Cannot set up HTTP: {e}")))?;
        let mut redirects = 0usize;
        loop {
            let ask = PermissionAsk {
                action: Action::Fetch,
                resource: url.to_string(),
                outside_workspace: false,
                title: format!("Fetch {url}"),
            };
            if let Permission::Deny { reason } = cx.permit(ask).await {
                return Err(ToolResult::error(denial_text(
                    &format!("fetching {url}"),
                    reason,
                )));
            }
            let mut resp = client
                .get(url.clone())
                .send()
                .await
                .map_err(|e| ToolResult::error(format!("Fetching {url} failed: {e}")))?;
            let status = resp.status();
            if status.is_redirection() {
                let location = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| {
                        ToolResult::error(format!("{url} redirected without a location."))
                    })?;
                let next = url.join(location).map_err(|e| {
                    ToolResult::error(format!("{url} redirected to a bad location: {e}"))
                })?;
                redirects += 1;
                if redirects > self.config.max_redirects {
                    return Err(ToolResult::error(format!(
                        "Too many redirects (more than {}).",
                        self.config.max_redirects
                    )));
                }
                if !matches!(next.scheme(), "http" | "https") {
                    return Err(ToolResult::error(format!(
                        "{url} redirected to a non-HTTP URL: {next}"
                    )));
                }
                url = next;
                continue;
            }
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let mut bytes = Vec::new();
            let mut truncated = false;
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| ToolResult::error(format!("Reading {url} failed: {e}")))?
            {
                let room = self.config.max_bytes - bytes.len();
                if chunk.len() > room {
                    bytes.extend_from_slice(&chunk[..room]);
                    truncated = true;
                    break;
                }
                bytes.extend_from_slice(&chunk);
            }
            return Ok(Body {
                url,
                status: status.as_u16(),
                content_type,
                bytes,
                truncated,
            });
        }
    }
}

fn is_textual(content_type: &str) -> bool {
    content_type.is_empty()
        || content_type.starts_with("text/")
        || content_type.contains("json")
        || content_type.contains("xml")
        || content_type.contains("javascript")
}

fn render(body: Body) -> ToolResult {
    let ct = body.content_type.as_str();
    let is_html = ct.contains("html");
    if !is_html && !is_textual(ct) {
        return ToolResult::error(format!(
            "{} returned `{ct}`, which is not text; it was not read.",
            body.url
        ));
    }
    let text = if is_html {
        html2text::from_read(body.bytes.as_slice(), 100)
            .unwrap_or_else(|_| String::from_utf8_lossy(&body.bytes).into_owned())
    } else {
        String::from_utf8_lossy(&body.bytes).into_owned()
    };
    let mut header = format!(
        "{} (HTTP {}, {}, {} bytes",
        body.url,
        body.status,
        if ct.is_empty() { "no content type" } else { ct },
        body.bytes.len()
    );
    if body.truncated {
        header.push_str(", cut at the size limit");
    }
    header.push(')');
    let mut result = ToolResult::text(format!("{header}\n\n{text}"));
    if let Some(ToolContent::Text(t)) = result.content.first_mut() {
        t.truncated = body.truncated;
    }
    if !(200..300).contains(&body.status) {
        result.outcome = ToolOutcome::Error;
    }
    result
}
