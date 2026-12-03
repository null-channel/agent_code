//! Connection status, for user interfaces and the stdio bridge.

use std::sync::Arc;
use std::time::Duration;

use ac_protocol::bridge::{BridgeState, BridgeStatusParams};
use ac_protocol::methods::{AuthTokenCreateResult, InitializeResult};

/// What the handshake of one connection produced.
///
/// Its `Debug` output (and so that of [`ConnectionStatus`] and
/// [`crate::Client`]) hides the paired token's secret.
#[derive(Clone, PartialEq)]
pub struct Handshake {
    /// Counts connections made by this client, starting at 1.
    pub connection: u64,
    /// The server's answer to `initialize`.
    pub initialize: InitializeResult,
    /// The token obtained by redeeming the configured pairing code, on the
    /// connection that redeemed it. The client uses it for every later
    /// reconnect; the caller should store `secret` if it wants to keep it.
    pub paired: Option<AuthTokenCreateResult>,
}

impl std::fmt::Debug for Handshake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `AuthTokenCreateResult`'s own `Debug` prints the secret.
        let paired = self.paired.as_ref().map(|p| &p.token);
        f.debug_struct("Handshake")
            .field("connection", &self.connection)
            .field("initialize", &self.initialize)
            .field("paired_token", &paired)
            .finish()
    }
}

/// The state of the client's connection.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionStatus {
    /// Opening a transport and handshaking. Calls made now wait.
    Connecting {
        /// Which attempt this is since the last connection that stayed up
        /// for [`crate::ClientConfig::stable_after`], starting at 1. A
        /// connection that dropped sooner counts as an attempt.
        attempt: u32,
    },
    /// Connected and initialised. Subscriptions are being restored.
    Connected(Arc<Handshake>),
    /// Not connected.
    Disconnected {
        /// Why, for logs and status lines.
        reason: String,
        /// When the next attempt starts. `None` when the client has stopped:
        /// it was closed, the server rejected it, or the backoff ran out.
        retry_in: Option<Duration>,
    },
}

impl ConnectionStatus {
    /// True when connected.
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected(_))
    }

    /// True when the client has stopped for good.
    pub fn is_stopped(&self) -> bool {
        matches!(self, Self::Disconnected { retry_in: None, .. })
    }

    /// The `bridge/status` notification an editor bridge sends for this
    /// status. `server` names the server as the bridge was told.
    pub fn bridge_status(&self, server: Option<String>) -> BridgeStatusParams {
        let (state, message, attempt) = match self {
            Self::Connecting { attempt } => (BridgeState::Connecting, None, Some(*attempt)),
            Self::Connected(_) => (BridgeState::Connected, None, None),
            Self::Disconnected { reason, .. } => {
                (BridgeState::Disconnected, Some(reason.clone()), None)
            }
        };
        BridgeStatusParams {
            state,
            server,
            message,
            attempt,
        }
    }
}
