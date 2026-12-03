//! Shared test helpers: a mock report receiver on 127.0.0.1, a settable
//! clock and a recording transport.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ac_store::Store;
use ac_telemetry::{
    Clock, EnvOverride, HttpTransport, SendError, Telemetry, TelemetryConfig, Transport,
};
use async_trait::async_trait;
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use time::OffsetDateTime;
use time::macros::datetime;
use url::Url;

/// One request the mock receiver got.
#[derive(Debug, Clone)]
pub struct Received {
    pub headers: Vec<(String, String)>,
    pub body: serde_json::Value,
}

#[derive(Clone)]
struct MockState {
    status: StatusCode,
    received: Arc<Mutex<Vec<Received>>>,
}

/// A local HTTP server that records every POST to `/report`.
pub struct MockReceiver {
    pub url: Url,
    received: Arc<Mutex<Vec<Received>>>,
}

impl MockReceiver {
    pub async fn start(status: StatusCode) -> Self {
        let received = Arc::new(Mutex::new(Vec::new()));
        let state = MockState {
            status,
            received: received.clone(),
        };
        let app = Router::new()
            .route("/report", post(handle))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            url: Url::parse(&format!("http://{addr}/report")).unwrap(),
            received,
        }
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

async fn handle(State(s): State<MockState>, headers: HeaderMap, body: Bytes) -> StatusCode {
    let headers = headers
        .iter()
        .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("?").to_owned()))
        .collect();
    let body = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    s.received.lock().unwrap().push(Received { headers, body });
    s.status
}

/// A clock the test sets by hand.
#[derive(Debug, Clone)]
pub struct ManualClock(Arc<Mutex<OffsetDateTime>>);

impl ManualClock {
    pub fn new(t: OffsetDateTime) -> Self {
        Self(Arc::new(Mutex::new(t)))
    }
    pub fn set(&self, t: OffsetDateTime) {
        *self.0.lock().unwrap() = t;
    }
    pub fn advance(&self, d: Duration) {
        let mut t = self.0.lock().unwrap();
        *t += d;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> OffsetDateTime {
        *self.0.lock().unwrap()
    }
}

/// A transport that records bodies in memory and answers with `result`.
#[derive(Debug, Clone)]
pub struct RecordingTransport {
    pub sent: Arc<Mutex<Vec<serde_json::Value>>>,
    pub attempts: Arc<Mutex<usize>>,
    pub fail: bool,
}

impl RecordingTransport {
    pub fn new(fail: bool) -> Self {
        Self {
            sent: Arc::default(),
            attempts: Arc::default(),
            fail,
        }
    }
    pub fn sent(&self) -> Vec<serde_json::Value> {
        self.sent.lock().unwrap().clone()
    }
    pub fn attempts(&self) -> usize {
        *self.attempts.lock().unwrap()
    }
}

#[async_trait]
impl Transport for RecordingTransport {
    async fn send(&self, _endpoint: &Url, body: Vec<u8>) -> Result<(), SendError> {
        *self.attempts.lock().unwrap() += 1;
        if self.fail {
            return Err(SendError::Status(503));
        }
        self.sent
            .lock()
            .unwrap()
            .push(serde_json::from_slice(&body).unwrap());
        Ok(())
    }
}

/// 2026-11-29 10:00 UTC.
pub const DAY1_MORNING: OffsetDateTime = datetime!(2026-11-29 10:00 UTC);

pub fn config(endpoint: Option<&Url>) -> TelemetryConfig {
    TelemetryConfig {
        endpoint: endpoint.cloned(),
        ..TelemetryConfig::default()
    }
}

/// Telemetry over an in-memory store, a manual clock and the real HTTP
/// transport (without proxy).
pub async fn http_telemetry(
    endpoint: Option<&Url>,
    env: EnvOverride,
) -> (Telemetry, Store, ManualClock) {
    let store = Store::open_in_memory().await.unwrap();
    let clock = ManualClock::new(DAY1_MORNING);
    let cfg = config(endpoint);
    let transport = HttpTransport::direct(cfg.timeout).unwrap();
    let t = Telemetry::open_with(
        store.clone(),
        cfg,
        env,
        Arc::new(clock.clone()),
        Arc::new(transport),
    )
    .await
    .unwrap();
    (t, store, clock)
}
