//! The WebSocket transport: one JSON-RPC message per text frame at `/ws`.

mod admission;
mod client;
mod frames;
mod gate;
mod pump;
mod server;

use std::time::Duration;

pub use client::{WsConnectOptions, connect_ws};
pub use server::{
    DEFAULT_HANDSHAKE_TIMEOUT, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_UNAUTHENTICATED,
    DEFAULT_MAX_UNAUTHENTICATED_PER_SOURCE, DEFAULT_UNAUTHENTICATED_BYTES, HEALTHZ_PATH, WS_PATH,
    WsListener, WsServerConfig,
};

/// The default limit on how long one outgoing frame may wait for the peer
/// to take it ([`WsServerConfig::send_timeout`],
/// [`WsConnectOptions::send_timeout`]).
pub const DEFAULT_SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// Keepalive pings on a WebSocket.
///
/// Every `interval` the side that set it sends a Ping. If nothing at all
/// (data, Ping, Pong or Close) has arrived from the peer for `timeout`, the
/// connection ends with [`crate::RecvError::KeepaliveTimeout`]. Pings from
/// the peer are answered automatically whether or not this is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keepalive {
    /// Time between pings (at least one millisecond; zero is raised to it).
    pub interval: Duration,
    /// Silence after which the peer is considered gone.
    pub timeout: Duration,
}

impl Default for Keepalive {
    /// A ping every 20 seconds; gone after 60 seconds of silence.
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(20),
            timeout: Duration::from_secs(60),
        }
    }
}
