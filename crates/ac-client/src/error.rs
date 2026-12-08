//! Typed errors of the client library.

use ac_protocol::{ErrorCode, ErrorObject};

/// Any error a transport or connector may produce.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CallError {
    /// The server answered with a JSON-RPC error. Decide behaviour from
    /// [`ErrorObject::code`] and its `data`, never from the message.
    #[error("server error {0}")]
    Rpc(ErrorObject),
    /// No response arrived within the call's timeout. A mutating call may
    /// still have taken effect: retry it with the same idempotency key (see
    /// [`crate::CallOptions::idempotency_key`]) to find out safely.
    #[error("call timed out")]
    Timeout,
    /// The client was closed or gave up reconnecting before a response
    /// arrived.
    #[error("client closed: {0}")]
    Closed(String),
    /// The params could not be serialised.
    #[error("could not encode params: {0}")]
    Encode(String),
    /// The result did not match the method's result type.
    #[error("could not decode result: {0}")]
    Decode(String),
    /// The session already has a subscription on this client.
    #[error("already subscribed to this session")]
    AlreadySubscribed,
}

impl CallError {
    /// The protocol error code, for [`CallError::Rpc`].
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            Self::Rpc(e) => Some(e.code),
            _ => None,
        }
    }

    /// The protocol error object, for [`CallError::Rpc`].
    pub fn rpc(&self) -> Option<&ErrorObject> {
        match self {
            Self::Rpc(e) => Some(e),
            _ => None,
        }
    }

    /// True for `unavailable`: what the call is for is on another computer
    /// the server relays, and that computer is not connected. The same call
    /// can work later, once `machine.changed` says the computer is back;
    /// retrying it before then only fails again.
    pub fn is_unavailable(&self) -> bool {
        self.code() == Some(ErrorCode::UNAVAILABLE)
    }

    /// For `unavailable`: the id of the computer that is not connected
    /// (`data.machine_id`). `None` for any other error, and for an
    /// `unavailable` from a server that did not name the computer.
    pub fn unavailable_machine(&self) -> Option<&str> {
        if !self.is_unavailable() {
            return None;
        }
        self.rpc()?.data.as_ref()?.machine_id.as_deref()
    }
}

/// Why a connection could not be established, or why the client stopped
/// reconnecting.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ConnectError {
    /// The server rejected the handshake (`initialize` or
    /// `auth/pair/redeem`), for example `unauthenticated` for a bad token or
    /// a bad pairing code. Not retried.
    #[error("handshake rejected: {0}")]
    Rejected(ErrorObject),
    /// The server answered with a protocol version this client does not
    /// speak. Not retried.
    #[error("server speaks protocol version {0}, which this client does not support")]
    UnsupportedProtocol(u32),
    /// The transport could not be opened or failed during the handshake.
    #[error("transport error: {0}")]
    Transport(String),
    /// The connector or the handshake took too long.
    #[error("connection attempt timed out")]
    Timeout,
    /// The server answered the handshake with something unreadable.
    #[error("bad handshake response: {0}")]
    BadResponse(String),
    /// Every reconnect attempt the backoff allows failed. Holds the last
    /// failure.
    #[error("gave up after {attempts} attempts; last error: {last}")]
    GaveUp {
        /// How many attempts were made.
        attempts: u32,
        /// The last failure, as text.
        last: String,
    },
    /// The client was closed.
    #[error("client closed")]
    Closed,
}

impl ConnectError {
    /// True when retrying cannot help: the server rejected the client or
    /// speaks an unsupported version.
    pub fn is_fatal(&self) -> bool {
        match self {
            Self::Rejected(e) => e.code != ErrorCode::INTERNAL_ERROR,
            Self::UnsupportedProtocol(_) | Self::GaveUp { .. } | Self::Closed => true,
            Self::Transport(_) | Self::Timeout | Self::BadResponse(_) => false,
        }
    }
}
