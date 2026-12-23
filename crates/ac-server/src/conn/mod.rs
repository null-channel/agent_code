//! The transport-agnostic connection API.
//!
//! This crate opens no sockets. A transport (`ac-net`, or a test) calls
//! [`crate::Server::connect`] with what it knows about the peer, then
//! pushes every incoming JSON-RPC message into the [`Connection`] and sends
//! every message the connection yields. Requests on one connection are
//! handled in order; responses and events come out of one bounded queue in
//! the order they were produced (see [`outbound`] for what happens when the
//! peer reads too slowly).
//!
//! The connection ends when the transport drops both halves, calls
//! [`ConnectionTx::close`], or when the server closes it (failed
//! authentication, a revoked token, a peer that stopped reading). After a
//! server-side close, [`ConnectionRx::recv`] still yields what was queued
//! (for example the error explaining why), then `None`.
//!
//! A peer that is not trusted local is held to small limits until its
//! `initialize` succeeds; see [`preauth`].

pub(crate) mod outbound;
pub(crate) mod preauth;
pub(crate) mod registry;

use std::collections::HashSet;
use std::sync::Arc;

use ac_protocol::framing::{FrameError, decode_line};
use ac_protocol::model::{ClientInfo, Scope};
use ac_protocol::{ErrorObject, Message, RpcId, RpcResponse, SessionId, TokenId};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::actor::Command;
use crate::hub::ConnectionId;
use crate::server::Shared;
use outbound::Outbound;
use preauth::AuthFlag;

/// What the transport knows about the peer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeerInfo {
    /// True for a peer the transport has already authenticated, such as a
    /// Unix socket with mode 0600 or stdio over SSH. It needs no token and
    /// holds every scope.
    pub trusted_local: bool,
    /// The transport verified that this connection uses TLS.
    pub tls: bool,
    /// The peer's address, for logs. Absent when not known.
    pub remote_addr: Option<String>,
}

impl PeerInfo {
    /// Secret entry is restricted to local transports or an encrypted link.
    pub(crate) fn allows_key_entry(&self) -> bool {
        self.trusted_local
            || self.tls
            || self
                .remote_addr
                .as_deref()
                .and_then(|a| a.parse::<std::net::SocketAddr>().ok())
                .is_some_and(|a| a.ip().to_canonical().is_loopback())
    }

    /// A trusted local peer (Unix socket, stdio): no token needed.
    pub fn trusted_local() -> Self {
        Self {
            trusted_local: true,
            tls: false,
            remote_addr: None,
        }
    }

    /// A network peer, which must present a token in `initialize`.
    pub fn network(remote_addr: Option<String>) -> Self {
        Self {
            trusted_local: false,
            tls: false,
            remote_addr,
        }
    }
}

/// The connection was closed; the message was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the connection is closed")]
pub struct ConnectionClosed;

/// Per-connection state, owned by the connection's task.
pub(crate) struct ConnState {
    pub id: ConnectionId,
    pub peer: PeerInfo,
    pub initialized: bool,
    pub client: Option<ClientInfo>,
    pub scopes: Vec<Scope>,
    pub token: Option<TokenId>,
    /// When the token expires.
    pub token_expires: Option<ac_protocol::Timestamp>,
    pub sessions: HashSet<SessionId>,
    pub pair_failures: u32,
    /// Set by a handler to close the connection after its response.
    pub close: bool,
    /// Set with `initialized`; lifts the limits on unauthenticated peers.
    pub authenticated: AuthFlag,
}

/// One client connection: push messages in with [`Connection::send`], take
/// messages out with [`Connection::recv`], or [`Connection::split`] it for a
/// transport with separate read and write tasks.
pub struct Connection {
    tx: ConnectionTx,
    rx: ConnectionRx,
}

/// The incoming half of a [`Connection`]. Cheap to clone.
#[derive(Clone)]
pub struct ConnectionTx {
    id: ConnectionId,
    inbound: mpsc::Sender<Message>,
    outbound: Arc<Outbound>,
    authenticated: AuthFlag,
}

/// The outgoing half of a [`Connection`]. Dropping it closes the
/// connection.
pub struct ConnectionRx {
    id: ConnectionId,
    outbound: Arc<Outbound>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("id", &self.tx.id)
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// The connection's id, unique within the server process.
    pub fn id(&self) -> ConnectionId {
        self.tx.id
    }

    /// Pushes one incoming message. See [`ConnectionTx::send`].
    pub async fn send(&self, msg: Message) -> Result<(), ConnectionClosed> {
        self.tx.send(msg).await
    }

    /// Pushes one framed line. See [`ConnectionTx::send_line`].
    pub async fn send_line(&self, line: &[u8]) -> Result<(), ConnectionClosed> {
        self.tx.send_line(line).await
    }

    /// The next outgoing message. See [`ConnectionRx::recv`].
    pub async fn recv(&mut self) -> Option<Message> {
        self.rx.recv().await
    }

    /// The next outgoing message if one is ready.
    pub fn try_recv(&mut self) -> Option<Message> {
        self.rx.try_recv()
    }

    /// Splits into the incoming and outgoing halves.
    pub fn split(self) -> (ConnectionTx, ConnectionRx) {
        (self.tx, self.rx)
    }

    /// Closes the connection.
    pub fn close(&self) {
        self.tx.close();
    }
}

impl ConnectionTx {
    /// The connection's id.
    pub fn id(&self) -> ConnectionId {
        self.id
    }

    /// Pushes one incoming message. Requests are handled in order; responses
    /// and notifications from the peer are ignored. Waits while the inbound
    /// queue is full.
    ///
    /// Until the peer has authenticated (a peer that is not trusted local),
    /// a message over 64 KiB, or one more while two are waiting, is
    /// answered with `unauthenticated` and closes the connection.
    pub async fn send(&self, msg: Message) -> Result<(), ConnectionClosed> {
        self.send_measured(msg, None).await
    }

    /// [`Self::send`], with the encoded length when the caller knows it.
    async fn send_measured(
        &self,
        msg: Message,
        len: Option<usize>,
    ) -> Result<(), ConnectionClosed> {
        if self.outbound.is_closed() {
            return Err(ConnectionClosed);
        }
        if !self.authenticated.is_set() {
            let queued = self.inbound.max_capacity() - self.inbound.capacity();
            if queued >= preauth::QUEUE {
                return self.refuse(None, "too many messages before `initialize`");
            }
            let large =
                len.map_or_else(|| preauth::too_large(&msg), |n| n > preauth::MESSAGE_BYTES);
            if large {
                let id = match &msg {
                    Message::Request(r) => Some(r.id.clone()),
                    _ => None,
                };
                return self.refuse(id, "message too large before `initialize`");
            }
        }
        self.inbound.send(msg).await.map_err(|_| ConnectionClosed)
    }

    /// Answers with `unauthenticated` and closes the connection.
    fn refuse(&self, id: Option<RpcId>, message: &str) -> Result<(), ConnectionClosed> {
        self.outbound.push_response(RpcResponse::error(
            id,
            ErrorObject::unauthenticated(message),
        ));
        self.outbound.close();
        Err(ConnectionClosed)
    }

    /// Pushes a JSON value. A value that is not a JSON-RPC message is
    /// answered with `invalid_request` at once.
    pub async fn send_value(&self, value: Value) -> Result<(), ConnectionClosed> {
        let id = request_id(&value);
        match Message::from_value(value) {
            Ok(m) => self.send(m).await,
            Err(e) => self.reject(id, e.to_error_object()),
        }
    }

    /// Pushes one line of the line framing (stdio, Unix socket), with or
    /// without its newline. Malformed input is answered with `parse_error`
    /// or `invalid_request` at once; empty lines are ignored.
    pub async fn send_line(&self, line: &[u8]) -> Result<(), ConnectionClosed> {
        // Checked before decoding: an unauthenticated peer's long line is
        // never parsed.
        let len = line.strip_suffix(b"\n").unwrap_or(line).len();
        if !self.authenticated.is_set() && len > preauth::MESSAGE_BYTES {
            return self.refuse(None, "message too large before `initialize`");
        }
        match decode_line(line) {
            Ok(m) => self.send_measured(m, Some(len)).await,
            Err(FrameError::Empty) => Ok(()),
            Err(FrameError::Json(e)) => self.reject(
                None,
                ErrorObject::new(
                    ac_protocol::ErrorCode::PARSE_ERROR,
                    format!("parse error: {e}"),
                ),
            ),
            Err(FrameError::Message(e)) => {
                let id = serde_json::from_slice::<Value>(line)
                    .ok()
                    .and_then(|v| request_id(&v));
                self.reject(id, e.to_error_object())
            }
            Err(e) => self.reject(
                None,
                ErrorObject::new(ac_protocol::ErrorCode::INVALID_REQUEST, e.to_string()),
            ),
        }
    }

    fn reject(&self, id: Option<RpcId>, e: ErrorObject) -> Result<(), ConnectionClosed> {
        if self.outbound.push_response(RpcResponse::error(id, e)) {
            Ok(())
        } else {
            Err(ConnectionClosed)
        }
    }

    /// Closes the connection from the transport's side.
    pub fn close(&self) {
        self.outbound.close();
    }
}

fn request_id(v: &Value) -> Option<RpcId> {
    v.get("id")
        .and_then(|id| serde_json::from_value::<RpcId>(id.clone()).ok())
}

impl ConnectionRx {
    /// The connection's id.
    pub fn id(&self) -> ConnectionId {
        self.id
    }

    /// The next message to send to the peer: a response or an `event`
    /// notification. `None` once the connection is closed and everything
    /// queued has been taken.
    pub async fn recv(&mut self) -> Option<Message> {
        self.outbound.recv().await
    }

    /// The next message if one is queued, without waiting.
    pub fn try_recv(&mut self) -> Option<Message> {
        self.outbound.try_recv()
    }
}

impl Drop for ConnectionRx {
    fn drop(&mut self) {
        self.outbound.close();
    }
}

/// Opens a connection and starts its task.
pub(crate) fn open(shared: &Arc<Shared>, peer: PeerInfo) -> Connection {
    let id = shared.next_conn_id();
    let limits = &shared.config.limits;
    let outbound = Outbound::new(limits.outbound_queue, shared.services.observer.clone());
    let (in_tx, in_rx) = mpsc::channel(limits.inbound_queue.max(1));
    let authenticated = AuthFlag::new(peer.trusted_local);
    shared.conns.add(id, outbound.clone());
    let state = ConnState {
        id,
        peer,
        initialized: false,
        client: None,
        scopes: Vec::new(),
        token: None,
        token_expires: None,
        sessions: HashSet::new(),
        pair_failures: 0,
        close: false,
        authenticated: authenticated.clone(),
    };
    tokio::spawn(run(shared.clone(), state, in_rx, outbound.clone()));
    Connection {
        tx: ConnectionTx {
            id,
            inbound: in_tx,
            outbound: outbound.clone(),
            authenticated,
        },
        rx: ConnectionRx { id, outbound },
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn run(
    shared: Arc<Shared>,
    mut state: ConnState,
    mut inbound: mpsc::Receiver<Message>,
    out: Arc<Outbound>,
) {
    // A peer that must authenticate has to do so in time.
    let deadline = (!state.peer.trusted_local)
        .then(|| Instant::now() + shared.config.limits.initialize_timeout);
    loop {
        let waiting = deadline.filter(|_| !state.initialized);
        let msg = tokio::select! {
            m = inbound.recv() => m,
            () = out.closed() => None,
            () = sleep_until(waiting), if waiting.is_some() => {
                out.push_response(RpcResponse::error(
                    None,
                    ErrorObject::unauthenticated("`initialize` did not complete in time"),
                ));
                None
            }
        };
        let Some(msg) = msg else { break };
        if let Message::Request(req) = msg {
            crate::probes::profile_future!(
                crate::profile::rpc(&req.method),
                crate::dispatch::handle(&shared, &mut state, &out, req)
            );
        }
        if state.close {
            break;
        }
    }
    out.close();
    for sid in state.sessions.drain() {
        let _ = shared
            .hub
            .send_live(&sid, Command::Unsubscribe { conn: state.id });
    }
    shared.relay.connection_closed(state.id);
    shared.feed.unsubscribe(state.id);
    shared.conns.remove(state.id);
}
