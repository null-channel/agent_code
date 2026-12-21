//! Shared HTTP plumbing: client construction, status-to-error mapping and
//! turning an SSE response body into a [`ModelStream`].

use std::collections::VecDeque;
use std::time::Duration;

use bytes::Bytes;
use futures::{Stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

use crate::config::{ProviderConfig, ProviderKind};
use crate::error::{LlmError, parse_retry_after};
use crate::events::{ModelStream, StreamEvent};
use crate::secret::ApiKey;
use crate::sse::{SseDecoder, SseEvent};

/// Build the HTTP client. No overall timeout: streams can run for many
/// minutes; dropping the stream cancels the request.
pub(crate) fn build_client(cfg: &ProviderConfig) -> Result<reqwest::Client, LlmError> {
    let connect = Duration::from_secs(cfg.options.connect_timeout_secs.unwrap_or(30));
    let mut b = reqwest::Client::builder().connect_timeout(connect);
    let compatible = cfg.kind == ProviderKind::OpenAiCompatible;
    if compatible {
        // A configured endpoint must not forward credentials or chat history.
        b = b.redirect(reqwest::redirect::Policy::none());
    }
    if cfg.base_url.as_ref().is_some_and(is_loopback)
        || (compatible && cfg.options.direct == Some(true))
    {
        // A local server is reached directly, never through a system proxy.
        b = b.no_proxy();
    }
    b.build()
        .map_err(|e| LlmError::Config(format!("could not build HTTP client: {e}")))
}

/// Whether a URL points at this machine.
pub(crate) fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// A header value marked sensitive so it is never printed by `Debug`.
pub(crate) fn secret_header(value: &str) -> Result<HeaderValue, LlmError> {
    let mut v = HeaderValue::from_str(value)
        .map_err(|_| LlmError::Config("header value contains invalid characters".to_owned()))?;
    v.set_sensitive(true);
    Ok(v)
}

/// The configured extra headers, all marked sensitive.
pub(crate) fn extra_headers(cfg: &ProviderConfig) -> Result<HeaderMap, LlmError> {
    let mut map = HeaderMap::new();
    for (k, v) in &cfg.headers {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|_| LlmError::Config(format!("invalid header name {k:?}")))?;
        map.insert(name, secret_header(v)?);
    }
    Ok(map)
}

/// `Authorization: Bearer <key>` as a sensitive header.
pub(crate) fn bearer(key: &ApiKey) -> Result<HeaderValue, LlmError> {
    secret_header(&format!("Bearer {}", key.expose()))
}

/// Join a base URL and a path without doubling slashes.
pub(crate) fn join(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// Send a request; return the response on 2xx, a typed error otherwise.
pub(crate) async fn send(req: reqwest::RequestBuilder) -> Result<reqwest::Response, LlmError> {
    let resp = req.send().await.map_err(LlmError::network)?;
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_retry_after);
    let body = resp.text().await.unwrap_or_default();
    tracing::debug!(
        status = status.as_u16(),
        "provider returned an error status"
    );
    Err(status_error(status.as_u16(), retry_after, &body))
}

/// Check the HTTP status without reading a response body supplied by the server.
pub(crate) async fn send_status_only(
    req: reqwest::RequestBuilder,
) -> Result<reqwest::Response, LlmError> {
    let resp = req.send().await.map_err(|err| {
        let message = if err.is_timeout() {
            "request timed out"
        } else {
            "could not reach the endpoint"
        };
        LlmError::Network(message.to_owned())
    })?;
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_retry_after);
    Err(status_error(status.as_u16(), retry_after, ""))
}

/// The parts of a provider error body we use.
#[derive(Debug, Default)]
pub(crate) struct ErrorBody {
    pub kind: Option<String>,
    pub code: Option<String>,
    pub message: String,
}

pub(crate) fn parse_error_body(body: &str) -> ErrorBody {
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => {
            return ErrorBody {
                message: truncate(body.trim()),
                ..ErrorBody::default()
            };
        }
    };
    let err = v.get("error").unwrap_or(&v);
    if let Some(s) = err.as_str() {
        return ErrorBody {
            message: truncate(s),
            ..ErrorBody::default()
        };
    }
    let s = |k: &str| err.get(k).and_then(Value::as_str).map(str::to_owned);
    let code = s("code").or_else(|| {
        err.get("details")
            .and_then(|d| d.get("error_code"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    ErrorBody {
        kind: s("type"),
        code,
        message: truncate(&s("message").unwrap_or_else(|| body.trim().to_owned())),
    }
}

fn truncate(s: &str) -> String {
    const MAX: usize = 600;
    if s.len() <= MAX {
        return s.to_owned();
    }
    let mut end = MAX;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

const QUOTA_CODES: &[&str] = &[
    "enforced_spend_limit_reached",
    "credit_balance_exhausted",
    "organization_spend_limit_exceeded",
    "project_spend_limit_exceeded",
    "organization_usage_limit_exceeded",
    "insufficient_quota",
];

fn is_context_too_long(e: &ErrorBody) -> bool {
    let m = e.message.to_ascii_lowercase();
    e.code.as_deref() == Some("context_length_exceeded")
        || m.contains("prompt is too long")
        || m.contains("maximum context length")
        || m.contains("context window")
        || m.contains("context length")
}

/// Map an HTTP status and error body to a typed error.
pub(crate) fn status_error(status: u16, retry_after: Option<Duration>, body: &str) -> LlmError {
    let e = parse_error_body(body);
    let message = if e.message.is_empty() {
        format!("HTTP {status}")
    } else {
        e.message.clone()
    };
    if e.kind.as_deref() == Some("overloaded_error") {
        return LlmError::Overloaded {
            message,
            retry_after,
        };
    }
    match status {
        401 => LlmError::Authentication(message),
        402 | 403 => LlmError::Permission(message),
        429 => LlmError::RateLimited {
            quota_exhausted: e.code.as_deref().is_some_and(|c| QUOTA_CODES.contains(&c)),
            message,
            retry_after,
        },
        503 | 529 => LlmError::Overloaded {
            message,
            retry_after,
        },
        408 => LlmError::Network(format!("request timed out: {message}")),
        409 => LlmError::Server { status, message },
        400 | 404 | 413 | 422 => {
            if is_context_too_long(&e) {
                LlmError::ContextTooLong(message)
            } else {
                LlmError::InvalidRequest(message)
            }
        }
        500..=599 => LlmError::Server { status, message },
        _ => LlmError::Protocol(format!("unexpected HTTP status {status}: {message}")),
    }
}

/// Map an error delivered inside a stream (by error type name) to a typed
/// error.
pub(crate) fn stream_error(kind: Option<&str>, code: Option<&str>, message: &str) -> LlmError {
    let message = message.to_owned();
    let body = ErrorBody {
        kind: kind.map(str::to_owned),
        code: code.map(str::to_owned),
        message: message.clone(),
    };
    let tag = code.or(kind).unwrap_or("");
    match tag {
        "overloaded_error" | "server_is_overloaded" | "service_unavailable_error" => {
            LlmError::Overloaded {
                message,
                retry_after: None,
            }
        }
        "rate_limit_error" | "rate_limit_exceeded" | "slow_down" => LlmError::RateLimited {
            message,
            retry_after: None,
            quota_exhausted: false,
        },
        t if QUOTA_CODES.contains(&t) => LlmError::RateLimited {
            message,
            retry_after: None,
            quota_exhausted: true,
        },
        "authentication_error" => LlmError::Authentication(message),
        "permission_error" | "billing_error" => LlmError::Permission(message),
        "invalid_request_error" | "not_found_error" | "request_too_large" | "invalid_prompt" => {
            if is_context_too_long(&body) {
                LlmError::ContextTooLong(message)
            } else {
                LlmError::InvalidRequest(message)
            }
        }
        "context_length_exceeded" => LlmError::ContextTooLong(message),
        _ => LlmError::Server {
            status: 500,
            message: if message.is_empty() {
                format!("stream error {tag}")
            } else {
                message
            },
        },
    }
}

/// Turns SSE events into stream events for one provider dialect.
pub(crate) trait EventParser: Send + 'static {
    /// Handle one SSE event. Push zero or more events to `out`; push a
    /// `Done` event when the response is complete.
    fn on_event(&mut self, ev: SseEvent, out: &mut Vec<StreamEvent>) -> Result<(), LlmError>;

    /// The body ended. Push `Done` if the dialect allows ending without an
    /// explicit terminator, or return an error.
    fn on_eof(&mut self, out: &mut Vec<StreamEvent>) -> Result<(), LlmError>;
}

struct Driver<S, P> {
    body: S,
    decoder: SseDecoder,
    parser: P,
    queue: VecDeque<Result<StreamEvent, LlmError>>,
    finished: bool,
    remaining_bytes: Option<usize>,
}

impl<S, P> Driver<S, P>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Unpin + Send,
    P: EventParser,
{
    fn absorb(&mut self, events: Vec<SseEvent>) {
        for ev in events {
            if self.finished {
                return;
            }
            let mut out = Vec::new();
            let res = self.parser.on_event(ev, &mut out);
            self.enqueue(out, res);
        }
    }

    fn enqueue(&mut self, out: Vec<StreamEvent>, res: Result<(), LlmError>) {
        for e in out {
            let done = matches!(e, StreamEvent::Done { .. });
            self.queue.push_back(Ok(e));
            if done {
                self.finished = true;
                return;
            }
        }
        if let Err(e) = res {
            self.queue.push_back(Err(e));
            self.finished = true;
        }
    }

    async fn next(&mut self) -> Option<Result<StreamEvent, LlmError>> {
        loop {
            if let Some(item) = self.queue.pop_front() {
                return Some(item);
            }
            if self.finished {
                return None;
            }
            match self.body.next().await {
                Some(Ok(chunk)) => {
                    if let Some(remaining) = &mut self.remaining_bytes {
                        let Some(left) = remaining.checked_sub(chunk.len()) else {
                            self.enqueue(Vec::new(), Err(response_too_large()));
                            continue;
                        };
                        *remaining = left;
                    }
                    let mut evs = Vec::new();
                    self.decoder.push(&chunk, &mut evs);
                    self.absorb(evs);
                }
                Some(Err(e)) => {
                    self.queue.push_back(Err(LlmError::network(e)));
                    self.finished = true;
                }
                None => {
                    let mut evs = Vec::new();
                    // Flush a final event that lacks its trailing blank line.
                    self.decoder.push(b"\n\n", &mut evs);
                    self.absorb(evs);
                    if !self.finished {
                        let mut out = Vec::new();
                        let res = self.parser.on_eof(&mut out);
                        self.enqueue(out, res);
                        self.finished = true;
                    }
                }
            }
        }
    }
}

/// Wrap an SSE response in a [`ModelStream`]. The stream owns the response
/// body, so dropping it closes the connection.
pub(crate) fn sse_stream<P: EventParser>(resp: reqwest::Response, parser: P) -> ModelStream {
    sse_stream_with_limit(resp, parser, None)
}

pub(crate) fn response_too_large() -> LlmError {
    LlmError::Protocol("response exceeded the size limit".to_owned())
}

pub(crate) fn sse_stream_with_limit<P: EventParser>(
    resp: reqwest::Response,
    parser: P,
    remaining_bytes: Option<usize>,
) -> ModelStream {
    let driver = Driver {
        body: Box::pin(resp.bytes_stream()),
        decoder: SseDecoder::default(),
        parser,
        queue: VecDeque::new(),
        finished: false,
        remaining_bytes,
    };
    ModelStream::new(futures::stream::unfold(driver, |mut d| async move {
        d.next().await.map(|item| (item, d))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_statuses() {
        let anth = |t: &str, m: &str| {
            format!(r#"{{"type":"error","error":{{"type":"{t}","message":"{m}"}}}}"#)
        };
        assert!(
            matches!(status_error(401, None, &anth("authentication_error", "bad key")), LlmError::Authentication(m) if m == "bad key")
        );
        assert!(matches!(
            status_error(403, None, ""),
            LlmError::Permission(_)
        ));
        assert!(matches!(
            status_error(
                400,
                None,
                &anth(
                    "invalid_request_error",
                    "prompt is too long: 1200000 tokens > 1000000 maximum"
                )
            ),
            LlmError::ContextTooLong(_)
        ));
        assert!(matches!(
            status_error(400, None, &anth("invalid_request_error", "x")),
            LlmError::InvalidRequest(_)
        ));
        let rl = status_error(
            429,
            Some(Duration::from_secs(3)),
            &anth("rate_limit_error", "slow"),
        );
        assert_eq!(rl.retry_after(), Some(Duration::from_secs(3)));
        assert!(rl.is_retryable());
        let spend = r#"{"type":"error","error":{"type":"rate_limit_error","message":"cap","details":{"error_code":"enforced_spend_limit_reached"}}}"#;
        assert!(!status_error(429, None, spend).is_retryable());
        let oa = r#"{"error":{"message":"too long","type":"invalid_request_error","code":"context_length_exceeded"}}"#;
        assert!(matches!(
            status_error(400, None, oa),
            LlmError::ContextTooLong(_)
        ));
        assert!(matches!(
            status_error(529, None, &anth("overloaded_error", "busy")),
            LlmError::Overloaded { .. }
        ));
        assert!(matches!(
            status_error(500, None, "oops"),
            LlmError::Server { status: 500, .. }
        ));
        assert!(status_error(502, None, "").is_retryable());
    }
}
