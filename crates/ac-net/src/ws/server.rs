//! The WebSocket listener: `/ws` upgrades, `/healthz`, a fallback service
//! for everything else, the Origin allowlist, TLS and the bind policy.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ac_protocol::PROTOCOL_VERSION;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

use super::Keepalive;
use super::pump::{spawn_connection, ws_config};
use crate::connection::Connection;
use crate::error::BindError;
use crate::peer::{PeerInfo, TransportKind};
use crate::policy::{OriginPolicy, check_bind};
use crate::tls::TlsServerConfig;

/// The WebSocket endpoint.
pub const WS_PATH: &str = "/ws";

/// The unauthenticated health endpoint. Returns `{"protocol": 1}` and
/// nothing else.
pub const HEALTHZ_PATH: &str = "/healthz";

/// Upgraded connections waiting for [`WsListener::accept`].
const ACCEPT_QUEUE: usize = 32;

/// The longest a client may take to finish the TLS handshake.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest a client may take to send its request headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);

/// How a [`WsListener`] serves.
#[derive(Debug, Clone)]
pub struct WsServerConfig {
    /// The address to listen on. Port 0 picks a free port.
    pub addr: SocketAddr,
    /// TLS; `None` for plaintext.
    pub tls: Option<TlsServerConfig>,
    /// Allow plaintext on an address other than loopback
    /// (`--allow-plaintext`).
    pub allow_plaintext: bool,
    /// Which `Origin` headers may upgrade.
    pub origins: OriginPolicy,
    /// Server-side keepalive pings; `None` disables them.
    pub keepalive: Option<Keepalive>,
    /// Serves every path other than `/ws` and `/healthz` (the web UI).
    /// `None` answers 404.
    pub fallback: Option<Router>,
}

impl WsServerConfig {
    /// Plaintext, the default Origin policy and default keepalive, no
    /// fallback.
    pub fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            tls: None,
            allow_plaintext: false,
            origins: OriginPolicy::new(),
            keepalive: Some(Keepalive::default()),
            fallback: None,
        }
    }
}

/// A listening WebSocket server. Dropping it stops accepting; connections
/// already handed out keep running.
#[derive(Debug)]
pub struct WsListener {
    local_addr: SocketAddr,
    tls: bool,
    incoming: mpsc::Receiver<Connection>,
    task: JoinHandle<()>,
}

#[derive(Clone)]
struct AppState {
    origins: Arc<OriginPolicy>,
    keepalive: Option<Keepalive>,
    conns: mpsc::Sender<Connection>,
}

/// Per-TCP-connection facts, injected into each request.
#[derive(Debug, Clone, Copy)]
struct ConnMeta {
    remote: SocketAddr,
    tls: bool,
}

impl WsListener {
    /// Applies the bind policy, binds and starts serving.
    pub async fn bind(config: WsServerConfig) -> Result<Self, BindError> {
        check_bind(config.addr, config.tls.is_some(), config.allow_plaintext)?;
        let listener = TcpListener::bind(config.addr)
            .await
            .map_err(BindError::io(format!("binding {}", config.addr)))?;
        let local_addr = listener
            .local_addr()
            .map_err(BindError::io("reading the bound address"))?;
        let (tx, incoming) = mpsc::channel(ACCEPT_QUEUE);
        let state = AppState {
            origins: Arc::new(config.origins),
            keepalive: config.keepalive,
            conns: tx,
        };
        let mut router = Router::new()
            .route(WS_PATH, get(upgrade))
            .route(HEALTHZ_PATH, get(healthz))
            .with_state(state);
        if let Some(fallback) = config.fallback {
            router = router.fallback_service(fallback);
        }
        let tls = config.tls.is_some();
        let acceptor = config.tls.map(|t| t.acceptor());
        let task = tokio::spawn(accept_loop(listener, acceptor, router));
        Ok(Self {
            local_addr,
            tls,
            incoming,
            task,
        })
    }

    /// The bound address (with the real port when 0 was asked for).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Whether the listener uses TLS.
    pub fn is_tls(&self) -> bool {
        self.tls
    }

    /// The next upgraded WebSocket connection. `None` only if the accept
    /// loop has stopped.
    pub async fn accept(&mut self) -> Option<Connection> {
        self.incoming.recv().await
    }
}

impl Drop for WsListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn accept_loop(
    listener: TcpListener,
    acceptor: Option<tokio_rustls::TlsAcceptor>,
    router: Router,
) {
    loop {
        let (tcp, remote) = match listener.accept().await {
            Ok(pair) => pair,
            Err(error) => {
                // Usually out of file descriptors: back off briefly.
                tracing::warn!(%error, "accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let _ = tcp.set_nodelay(true);
        let meta = ConnMeta {
            remote,
            tls: acceptor.is_some(),
        };
        let service = router.clone().layer(Extension(meta));
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            match acceptor {
                None => serve_http(tcp, service).await,
                Some(acceptor) => {
                    match tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
                        Ok(Ok(stream)) => serve_http(stream, service).await,
                        Ok(Err(error)) => tracing::debug!(%remote, %error, "TLS handshake failed"),
                        Err(_) => tracing::debug!(%remote, "TLS handshake timed out"),
                    }
                }
            }
        });
    }
}

async fn serve_http<I>(io: I, service: Router)
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let result = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .serve_connection(TokioIo::new(io), TowerToHyperService::new(service))
        .with_upgrades()
        .await;
    if let Err(error) = result {
        tracing::debug!(%error, "HTTP connection ended with an error");
    }
}

async fn healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "protocol": PROTOCOL_VERSION }))
}

fn reject(status: StatusCode, message: &'static str) -> Response {
    (status, message).into_response()
}

fn header_has_token(headers: &HeaderMap, name: header::HeaderName, token: &str) -> bool {
    headers.get_all(name).iter().any(|v| {
        v.to_str().is_ok_and(|s| {
            s.split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    })
}

/// The Origin header: `Ok(None)` when absent, `Err` when repeated or not
/// visible ASCII.
fn origin_of(headers: &HeaderMap) -> Result<Option<String>, ()> {
    let mut values = headers.get_all(header::ORIGIN).iter();
    match (values.next(), values.next()) {
        (None, _) => Ok(None),
        (Some(v), None) => v.to_str().map(|s| Some(s.to_owned())).map_err(|_| ()),
        (Some(_), Some(_)) => Err(()),
    }
}

async fn upgrade(
    State(state): State<AppState>,
    Extension(meta): Extension<ConnMeta>,
    mut request: Request,
) -> Response {
    let headers = request.headers();
    let Ok(origin) = origin_of(headers) else {
        return reject(StatusCode::FORBIDDEN, "invalid Origin header");
    };
    if !state.origins.allows(origin.as_deref()) {
        tracing::info!(remote = %meta.remote, ?origin, "refused WebSocket upgrade from origin");
        return reject(StatusCode::FORBIDDEN, "origin not allowed");
    }
    if !header_has_token(headers, header::UPGRADE, "websocket")
        || !header_has_token(headers, header::CONNECTION, "upgrade")
    {
        return reject(StatusCode::UPGRADE_REQUIRED, "expected a WebSocket upgrade");
    }
    if headers
        .get(header::SEC_WEBSOCKET_VERSION)
        .is_none_or(|v| v.as_bytes() != b"13")
    {
        let mut response = reject(
            StatusCode::UPGRADE_REQUIRED,
            "unsupported WebSocket version",
        );
        response.headers_mut().insert(
            header::SEC_WEBSOCKET_VERSION,
            HeaderValue::from_static("13"),
        );
        return response;
    }
    let Some(key) = headers.get(header::SEC_WEBSOCKET_KEY) else {
        return reject(StatusCode::BAD_REQUEST, "missing Sec-WebSocket-Key");
    };
    let accept = derive_accept_key(key.as_bytes());
    let Ok(accept) = HeaderValue::from_str(&accept) else {
        return reject(StatusCode::INTERNAL_SERVER_ERROR, "bad accept key");
    };
    let on_upgrade = hyper::upgrade::on(&mut request);

    let mut peer = PeerInfo::new(TransportKind::WebSocket);
    peer.remote_addr = Some(meta.remote);
    peer.origin = origin;
    peer.tls = meta.tls;
    tokio::spawn(async move {
        let upgraded = match on_upgrade.await {
            Ok(u) => u,
            Err(error) => {
                tracing::debug!(%error, "WebSocket upgrade failed");
                return;
            }
        };
        let ws = WebSocketStream::from_raw_socket(
            TokioIo::new(upgraded),
            Role::Server,
            Some(ws_config()),
        )
        .await;
        let conn = spawn_connection(ws, peer, state.keepalive);
        // If the listener is gone the connection is dropped, which closes it.
        let _ = state.conns.send(conn).await;
    });

    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let h = response.headers_mut();
    h.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    h.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    h.insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    response
}
