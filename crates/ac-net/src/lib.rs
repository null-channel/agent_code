//! `ac-net`: the transports that carry JSON-RPC messages between agentcode
//! servers and clients.
//!
//! Owner: C2 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/protocol.md` sections 2 and 3; `docs/architecture.md`
//! section 7; `docs/clients.md` section 1.
//!
//! This crate moves messages. It does not interpret methods, check tokens or
//! know about sessions: the server reads [`PeerInfo`] and decides what a
//! connection must prove. The one exception is the WebSocket listener's
//! limits on unauthenticated peers: it watches for the server's successful
//! answer to `initialize` to know when to lift them (see
//! [`WsServerConfig::unauthenticated_bytes`]).
//!
//! Every transport produces the same [`Connection`]: a [`futures::Stream`] of
//! incoming [`Message`]s with typed [`RecvError`]s and a [`futures::Sink`]
//! of outgoing ones. The size limit
//! ([`ac_protocol::framing::MAX_MESSAGE_BYTES`]) is enforced in both
//! directions.
//!
//! | Side | Transport | Entry point |
//! |------|-----------|-------------|
//! | server | Unix socket | [`UnixListener::bind`], [`UnixListener::accept`] |
//! | server | WebSocket (`/ws`, `/healthz`, fallback) | [`WsListener::bind`], [`WsListener::accept`] |
//! | client | Unix socket | [`connect_unix`] |
//! | client | `ws://`, `wss://` | [`connect_ws`] |
//! | client | child process (SSH) | [`connect_command`], [`ssh_command`] |
//! | either | any reader and writer | [`from_io`], [`stdio`], [`memory_pair`] |
//!
//! Policies: [`check_bind`] (plaintext only on loopback unless allowed),
//! [`OriginPolicy`] (WebSocket Origin allowlist). TLS: [`TlsServerConfig`],
//! [`generate_self_signed`], [`TlsClientOptions`], [`CertFingerprint`].
//! Paths: [`default_socket_path`].
//!
//! All async functions must run inside a Tokio runtime.
//!
//! [`Message`]: ac_protocol::Message

mod child;
mod connection;
mod error;
mod line;
mod paths;
mod peer;
mod policy;
mod throttle;
pub mod tls;
mod unix;
mod ws;

pub use child::{connect_command, ssh_command};
pub use connection::{Connection, ConnectionReader, ConnectionWriter, MessageSink, MessageStream};
pub use error::{BindError, ConnectError, RecvError, SendError};
pub use line::{from_io, memory_pair, stdio};
pub use paths::{
    SOCKET_DIR_NAME, SOCKET_FILE_NAME, current_uid, default_socket_dir, default_socket_path,
    socket_dir_for,
};
pub use peer::{PeerInfo, TransportKind};
pub use policy::{OriginPolicy, TAURI_ORIGINS, check_bind, is_loopback};
pub use tls::client::{TlsClientOptions, TrustRoots};
pub use tls::{
    CertFingerprint, SelfSigned, TlsError, TlsServerConfig, generate_self_signed, write_self_signed,
};
pub use unix::{UnixListener, connect_unix};
pub use ws::{
    DEFAULT_HANDSHAKE_TIMEOUT, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_UNAUTHENTICATED,
    DEFAULT_MAX_UNAUTHENTICATED_PER_SOURCE, DEFAULT_SEND_TIMEOUT, DEFAULT_UNAUTHENTICATED_BYTES,
    HEALTHZ_PATH, Keepalive, WS_PATH, WsConnectOptions, WsListener, WsServerConfig, connect_ws,
};
