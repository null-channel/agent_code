//! Typed errors for receiving, sending, binding and connecting.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use ac_protocol::error::{ErrorCode, ErrorObject};
use ac_protocol::framing::FrameError;
use ac_protocol::jsonrpc::{RpcId, RpcResponse};

use crate::tls::{CertFingerprint, TlsError};

/// An item the incoming side of a connection could not turn into a message.
///
/// Check [`RecvError::is_fatal`]: after a non-fatal error the stream goes on
/// with the next message; after a fatal one it ends.
#[derive(Debug, thiserror::Error)]
pub enum RecvError {
    /// One message was unreadable and has been discarded: not UTF-8, not
    /// JSON, not a JSON-RPC message, or (on line transports) over the size
    /// limit. Not fatal. `id` is the request id when the JSON could be read
    /// far enough to find one, so the receiver can answer it.
    #[error("malformed message: {error}")]
    Malformed {
        /// What was wrong with it.
        error: FrameError,
        /// The `id` member, if the message was a JSON object with a valid id.
        id: Option<RpcId>,
    },
    /// A WebSocket binary frame. The protocol uses text frames only. Not
    /// fatal.
    #[error("binary WebSocket frames are not part of the protocol")]
    BinaryFrame,
    /// The peer sent a WebSocket message over the size limit. WebSocket
    /// cannot skip a message, so the connection is closed. Fatal.
    #[error("the peer sent a message over the {max} byte limit")]
    TooLarge {
        /// The limit.
        max: usize,
    },
    /// No frame arrived from the peer within the keepalive timeout. Fatal.
    #[error("no reply to keepalive pings within {0:?}")]
    KeepaliveTimeout(Duration),
    /// The peer did not take an outgoing frame within the send timeout (it
    /// stopped reading and the socket buffers are full). Fatal.
    #[error("the peer took no data for {0:?}")]
    SendTimeout(Duration),
    /// The child process of a command transport exited unsuccessfully.
    /// Always the last item. Fatal.
    #[error("the child process exited with {0}")]
    ChildExited(ExitStatus),
    /// A WebSocket protocol error. Fatal.
    #[error("websocket error: {0}")]
    WebSocket(String),
    /// An I/O error on the underlying stream. Fatal.
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl RecvError {
    /// Whether the connection is finished. A fatal error is followed by the
    /// end of the stream.
    pub fn is_fatal(&self) -> bool {
        !matches!(self, Self::Malformed { .. } | Self::BinaryFrame)
    }

    /// The JSON-RPC error response a receiver should send back for a
    /// discarded message, or `None` when there is nothing to answer.
    ///
    /// Unparseable JSON is `parse_error` with a `null` id; anything else
    /// unreadable is `invalid_request`, with the request's id when known.
    pub fn to_error_response(&self) -> Option<RpcResponse> {
        match self {
            Self::Malformed { error, id } => {
                let code = match error {
                    FrameError::Json(_) | FrameError::InvalidUtf8 => ErrorCode::PARSE_ERROR,
                    _ => ErrorCode::INVALID_REQUEST,
                };
                Some(RpcResponse::error(
                    id.clone(),
                    ErrorObject::new(code, error.to_string()),
                ))
            }
            Self::BinaryFrame => Some(RpcResponse::error(
                None,
                ErrorObject::new(ErrorCode::INVALID_REQUEST, self.to_string()),
            )),
            _ => None,
        }
    }
}

/// Why a message could not be sent.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The encoded message is over [`ac_protocol::framing::MAX_MESSAGE_BYTES`].
    /// Nothing was sent and the connection is still usable.
    #[error("message of {len} bytes exceeds the {max} byte limit")]
    TooLarge {
        /// The encoded length.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// The message could not be serialised. Nothing was sent.
    #[error("could not encode message: {0}")]
    Encode(String),
    /// The connection is closed.
    #[error("connection closed")]
    Closed,
    /// An I/O error on the underlying stream.
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<FrameError> for SendError {
    fn from(e: FrameError) -> Self {
        match e {
            FrameError::TooLarge { len, max } => Self::TooLarge { len, max },
            other => Self::Encode(other.to_string()),
        }
    }
}

/// Why a listener could not start.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    /// Plaintext WebSocket on an address other than loopback, without the
    /// caller allowing it (`--allow-plaintext`).
    #[error(
        "refusing to listen on {addr} without TLS: only loopback addresses may be plaintext unless plaintext is explicitly allowed"
    )]
    PlaintextNonLoopback {
        /// The requested address.
        addr: SocketAddr,
    },
    /// Another server is live on this Unix socket.
    #[error("another server is already listening on {path}")]
    AlreadyRunning {
        /// The socket path.
        path: PathBuf,
    },
    /// Something other than a socket is at the socket path; it is left alone.
    #[error("{path} exists and is not a socket")]
    NotASocket {
        /// The socket path.
        path: PathBuf,
    },
    /// The socket's directory is unsafe: a symlink, not a directory, owned
    /// by another user, or an existing directory that group or others can
    /// write to. `reason` says which.
    #[error("unsafe socket directory {path}: {reason}")]
    UnsafeDirectory {
        /// The directory.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// The socket path has no parent directory.
    #[error("invalid socket path {path}")]
    InvalidPath {
        /// The path.
        path: PathBuf,
    },
    /// The TLS configuration could not be loaded.
    #[error(transparent)]
    Tls(#[from] TlsError),
    /// An I/O error while binding.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The error.
        source: io::Error,
    },
}

impl BindError {
    pub(crate) fn io(context: impl Into<String>) -> impl FnOnce(io::Error) -> Self {
        let context = context.into();
        move |source| Self::Io { context, source }
    }
}

/// Why a client connection could not be established.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Nothing is listening at the Unix socket path (missing or stale).
    #[error("no server is listening at {path}")]
    NotRunning {
        /// The socket path.
        path: PathBuf,
    },
    /// The socket's directory could have been planted by another user: it
    /// is owned by someone other than this user or root, or others can
    /// write to it.
    #[error("refusing to connect through unsafe directory {path}: {reason}")]
    UnsafeDirectory {
        /// The directory.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// The URL is not a usable `ws://` or `wss://` URL.
    #[error("invalid server URL `{url}`: {reason}")]
    InvalidUrl {
        /// The URL as given.
        url: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The server's certificate does not match the pinned fingerprint.
    #[error("server certificate fingerprint {actual} does not match the pinned {expected}")]
    PinMismatch {
        /// The pinned fingerprint.
        expected: CertFingerprint,
        /// What the server presented.
        actual: CertFingerprint,
    },
    /// TLS configuration or handshake failure.
    #[error(transparent)]
    Tls(#[from] TlsError),
    /// The server answered the WebSocket upgrade with an HTTP error status
    /// (403 for a refused Origin).
    #[error("server refused the WebSocket upgrade with HTTP {status}")]
    Rejected {
        /// The HTTP status code.
        status: u16,
    },
    /// The WebSocket handshake failed for another reason.
    #[error("websocket handshake failed: {0}")]
    Handshake(String),
    /// The connection attempt timed out.
    #[error("timed out connecting to {0}")]
    Timeout(String),
    /// The child process could not be started.
    #[error("could not start `{program}`: {source}")]
    Spawn {
        /// The program.
        program: String,
        /// The error.
        source: io::Error,
    },
    /// Any other I/O error.
    #[error(transparent)]
    Io(#[from] io::Error),
}
