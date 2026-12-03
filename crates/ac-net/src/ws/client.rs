//! Connecting to a server over `ws://` or `wss://`.

use std::net::SocketAddr;
use std::time::Duration;

use http::HeaderValue;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use url::{Host, Url};

use super::pump::{spawn_connection, ws_config};
use super::server::WS_PATH;
use super::{DEFAULT_SEND_TIMEOUT, Keepalive};
use crate::connection::Connection;
use crate::error::ConnectError;
use crate::peer::{PeerInfo, TransportKind};
use crate::tls::TlsError;
use crate::tls::client::TlsClientOptions;

/// How [`connect_ws`] connects.
#[derive(Debug, Clone)]
pub struct WsConnectOptions {
    /// Certificate verification for `wss://`.
    pub tls: TlsClientOptions,
    /// Client-side keepalive pings; `None` disables them (the server's pings
    /// are still answered).
    pub keepalive: Option<Keepalive>,
    /// Limit for the TCP connect, TLS and WebSocket handshakes together.
    pub connect_timeout: Duration,
    /// An `Origin` header to send. Non-browser clients normally send none.
    pub origin: Option<String>,
    /// The longest one outgoing frame may wait for the server to take it,
    /// whether or not keepalive is on (see
    /// [`super::WsServerConfig::send_timeout`]).
    pub send_timeout: Duration,
}

impl Default for WsConnectOptions {
    fn default() -> Self {
        Self {
            tls: TlsClientOptions::default(),
            keepalive: Some(Keepalive::default()),
            connect_timeout: Duration::from_secs(10),
            origin: None,
            send_timeout: DEFAULT_SEND_TIMEOUT,
        }
    }
}

fn invalid(url: &str, reason: impl Into<String>) -> ConnectError {
    ConnectError::InvalidUrl {
        url: url.to_owned(),
        reason: reason.into(),
    }
}

/// Connects to `ws://host[:port][/path]` or `wss://...`. With no path (or
/// `/`), the path is `/ws`.
pub async fn connect_ws(url: &str, options: &WsConnectOptions) -> Result<Connection, ConnectError> {
    let mut parsed = Url::parse(url).map_err(|e| invalid(url, e.to_string()))?;
    let secure = match parsed.scheme() {
        "ws" => false,
        "wss" => true,
        other => return Err(invalid(url, format!("scheme `{other}` is not ws or wss"))),
    };
    if parsed.path().is_empty() || parsed.path() == "/" {
        parsed.set_path(WS_PATH);
    }
    let host = parsed
        .host()
        .map(|h| h.to_owned())
        .ok_or_else(|| invalid(url, "no host"))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| invalid(url, "no port"))?;
    if !secure && options.tls.expects_tls() {
        // The certificate settings show TLS was meant; going ahead would
        // send the token in plaintext without checking anything.
        return Err(invalid(
            url,
            "a certificate fingerprint, CA file or trust setting is given but the URL is \
             ws:// (plaintext); use wss://",
        ));
    }

    let attempt = async {
        let tcp = match &host {
            Host::Domain(d) => TcpStream::connect((d.as_str(), port)).await?,
            Host::Ipv4(ip) => TcpStream::connect(SocketAddr::from((*ip, port))).await?,
            Host::Ipv6(ip) => TcpStream::connect(SocketAddr::from((*ip, port))).await?,
        };
        let _ = tcp.set_nodelay(true);
        let mut peer = PeerInfo::new(TransportKind::WebSocket);
        peer.remote_addr = tcp.peer_addr().ok();
        peer.tls = secure;
        if !secure {
            return handshake(&parsed, tcp, peer, options).await;
        }
        let tls = options.tls.build()?;
        let name = match &host {
            Host::Domain(d) => ServerName::try_from(d.clone())
                .map_err(|e| invalid(url, format!("bad host name: {e}")))?,
            Host::Ipv4(ip) => ServerName::IpAddress(std::net::IpAddr::V4(*ip).into()),
            Host::Ipv6(ip) => ServerName::IpAddress(std::net::IpAddr::V6(*ip).into()),
        };
        let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::clone(&tls.config));
        let stream = match connector.connect(name, tcp).await {
            Ok(s) => s,
            Err(e) => {
                return Err(match (options.tls.pinned_fingerprint, tls.pin_mismatch()) {
                    (Some(expected), Some(actual)) => {
                        ConnectError::PinMismatch { expected, actual }
                    }
                    _ => ConnectError::Tls(TlsError::Handshake(e.to_string())),
                });
            }
        };
        handshake(&parsed, stream, peer, options).await
    };
    tokio::time::timeout(options.connect_timeout, attempt)
        .await
        .map_err(|_| ConnectError::Timeout(url.to_owned()))?
}

async fn handshake<S>(
    url: &Url,
    stream: S,
    peer: PeerInfo,
    options: &WsConnectOptions,
) -> Result<Connection, ConnectError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|e| ConnectError::Handshake(e.to_string()))?;
    if let Some(origin) = &options.origin {
        let value = HeaderValue::from_str(origin)
            .map_err(|e| ConnectError::Handshake(format!("bad Origin: {e}")))?;
        request.headers_mut().insert(http::header::ORIGIN, value);
    }
    let (ws, _response) =
        tokio_tungstenite::client_async_with_config(request, stream, Some(ws_config()))
            .await
            .map_err(|e| match e {
                tungstenite::Error::Http(response) => ConnectError::Rejected {
                    status: response.status().as_u16(),
                },
                tungstenite::Error::Io(e) => ConnectError::Io(e),
                other => ConnectError::Handshake(other.to_string()),
            })?;
    Ok(spawn_connection(
        ws,
        peer,
        options.keepalive,
        options.send_timeout,
        None,
    ))
}
