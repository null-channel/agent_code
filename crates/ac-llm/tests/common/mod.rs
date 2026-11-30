//! A mock HTTP server on 127.0.0.1 that records requests and plays back
//! canned responses. Nothing leaves the machine.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, Response, StatusCode};
use futures::StreamExt;
use tokio::sync::oneshot;

use ac_llm::{ApiKeySource, ProviderConfig, ProviderKind, ProviderOptions};

#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    pub uri: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl Recorded {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

/// How a reply ends after its chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Close,
    /// Abort the connection with an error.
    Abort,
    /// Never finish; signal when the client goes away.
    Hang,
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub chunks: Vec<String>,
    pub end: End,
}

impl Reply {
    pub fn sse(body: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            chunks: split_chunks(body),
            end: End::Close,
        }
    }
    pub fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            chunks: vec![body.to_owned()],
            end: End::Close,
        }
    }
    pub fn with_header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn ending(mut self, end: End) -> Self {
        self.end = end;
        self
    }
}

/// Split a transcript into odd-sized chunks so events straddle reads.
fn split_chunks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    let mut n = 7;
    while !rest.is_empty() {
        let mut end = n.min(rest.len());
        while !rest.is_char_boundary(end) {
            end += 1;
        }
        out.push(rest[..end].to_owned());
        rest = &rest[end..];
        n = n * 3 % 211 + 5;
    }
    out
}

/// A predicate on an error, for table-driven tests.
pub type ErrCheck = fn(&ac_llm::LlmError) -> bool;

pub struct Mock {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
    pub disconnected: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
}

impl Mock {
    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
    pub fn last(&self) -> Recorded {
        self.requests()
            .last()
            .cloned()
            .expect("no request recorded")
    }
}

struct DropSignal(Option<oneshot::Sender<()>>);
impl Drop for DropSignal {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

/// Serve `replies` in order (the last one repeats).
pub async fn serve(replies: Vec<Reply>) -> Mock {
    let requests: Arc<Mutex<Vec<Recorded>>> = Arc::default();
    let disconnected: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::default();
    let replies = Arc::new(Mutex::new((replies, 0usize)));
    let (reqs, disc) = (requests.clone(), disconnected.clone());
    let handler = move |req: Request| {
        let reqs = reqs.clone();
        let disc = disc.clone();
        let replies = replies.clone();
        async move {
            let (parts, body) = req.into_parts();
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            let headers = parts
                .headers
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
                .collect();
            reqs.lock().unwrap().push(Recorded {
                method: parts.method.to_string(),
                uri: parts.uri.to_string(),
                headers,
                body: String::from_utf8(body.to_vec()).unwrap(),
            });
            let reply = {
                let mut g = replies.lock().unwrap();
                let i = g.1.min(g.0.len() - 1);
                g.1 += 1;
                g.0[i].clone()
            };
            let (tx, rx) = oneshot::channel();
            *disc.lock().unwrap() = Some(rx);
            let guard = DropSignal(Some(tx));
            let end = reply.end;
            let chunks = futures::stream::iter(
                reply
                    .chunks
                    .into_iter()
                    .map(|c| Ok::<Bytes, std::io::Error>(Bytes::from(c))),
            );
            let tail = futures::stream::once(async move {
                let _guard = guard;
                match end {
                    End::Close => None,
                    End::Abort => {
                        // Let the headers and earlier chunks reach the client first.
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        Some(Err(std::io::Error::other("connection reset by mock")))
                    }
                    End::Hang => {
                        futures::future::pending::<()>().await;
                        None
                    }
                }
            })
            .filter_map(|x| async move { x });
            let mut resp = Response::new(Body::from_stream(chunks.chain(tail)));
            *resp.status_mut() = StatusCode::from_u16(reply.status).unwrap();
            for (k, v) in reply.headers {
                resp.headers_mut().insert(
                    HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    HeaderValue::from_str(&v).unwrap(),
                );
            }
            Ok::<_, Infallible>(resp)
        }
    };
    let app = axum::Router::new().fallback(handler);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Mock {
        base: format!("http://{addr}"),
        requests,
        disconnected,
    }
}

/// A provider config pointing at the mock, keyed by an env var the test
/// sets.
pub fn config(kind: ProviderKind, base: &str, key_env: Option<&str>) -> ProviderConfig {
    ProviderConfig {
        kind,
        base_url: Some(base.parse().unwrap()),
        api_key: key_env.map(|e| ApiKeySource::Env(e.to_owned())),
        headers: BTreeMap::new(),
        options: ProviderOptions::default(),
    }
}

/// Collect every item of a stream.
pub async fn collect(
    mut s: ac_llm::ModelStream,
) -> Vec<Result<ac_llm::StreamEvent, ac_llm::LlmError>> {
    let mut out = Vec::new();
    while let Some(ev) = s.next().await {
        out.push(ev);
    }
    out
}

/// Format an SSE transcript from (event, data) pairs.
pub fn sse(events: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (e, d) in events {
        if !e.is_empty() {
            s.push_str(&format!("event: {e}\n"));
        }
        s.push_str(&format!("data: {d}\n\n"));
    }
    s
}
