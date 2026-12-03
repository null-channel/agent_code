//! The client handle.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use ac_protocol::SessionId;
use ac_protocol::methods::{ClientMethod, client_method};
use ac_protocol::sync::SubscribeWindow;
use serde_json::{Map, Value};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_stream::wrappers::WatchStream;

use crate::actor::{Actor, Pairing, Shared, State};
use crate::command::Command;
use crate::config::ClientConfig;
use crate::error::{CallError, ConnectError};
use crate::mirror::SessionMirror;
use crate::mirrored::MirroredSession;
use crate::queue::queue;
use crate::status::{ConnectionStatus, Handshake};
use crate::subscription::{Notifications, ServerFeed, SessionSubscription};
use crate::transport::Connector;

/// Options for one call.
#[derive(Debug, Clone, Default)]
pub struct CallOptions {
    /// Overrides [`ClientConfig::call_timeout`].
    pub timeout: Option<Duration>,
    /// The idempotency key for a mutating call. Absent to let the client
    /// generate one. Pass the key of an earlier call that timed out to retry
    /// it safely. Ignored for methods that are not mutating.
    pub idempotency_key: Option<String>,
}

/// Options for [`Client::subscribe_session`].
#[derive(Debug, Clone, Default)]
pub struct SubscribeOptions {
    /// The last `seq` the caller already holds, for a replay instead of a
    /// snapshot. Absent for a snapshot.
    pub after_seq: Option<u64>,
    /// How much a snapshot includes. Absent for the server's defaults.
    pub window: Option<SubscribeWindow>,
}

struct Inner {
    cmd: mpsc::UnboundedSender<Command>,
    next_id: AtomicI64,
    next_token: AtomicU64,
    status: watch::Receiver<ConnectionStatus>,
    shared: Arc<Shared>,
    call_timeout: Duration,
    event_buffer: usize,
}

/// A connection to an agentcode server that survives disconnects.
///
/// Cheap to clone; every clone talks to the same connection task. The task
/// stops when the last clone is dropped or [`Client::close`] is called.
///
/// Must be created inside a Tokio runtime: it spawns its connection task.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("status", &*self.inner.status.borrow())
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Starts connecting in the background and returns at once. Calls made
    /// before the connection is up wait for it (within their timeout). The
    /// client retries according to [`ClientConfig::backoff`]; watch
    /// [`Client::status`] for progress.
    pub fn start(config: ClientConfig, connector: impl Connector) -> Self {
        Self::spawn(config, Arc::new(connector), false)
    }

    /// Connects and waits for the first handshake to finish. Fails if the
    /// first attempt fails; after that, the client reconnects on its own.
    pub async fn connect(
        config: ClientConfig,
        connector: impl Connector,
    ) -> Result<Self, ConnectError> {
        let client = Self::spawn(config, Arc::new(connector), true);
        client.wait_connected().await?;
        Ok(client)
    }

    fn spawn(config: ClientConfig, connector: Arc<dyn Connector>, fail_fast: bool) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (status_tx, status_rx) = watch::channel(ConnectionStatus::Connecting { attempt: 1 });
        let shared = Arc::new(Shared::default());
        let pairing = config.pairing_code.clone().map(|code| Pairing {
            code,
            key: new_key(),
        });
        let actor = Actor {
            connector,
            token: config.token.clone(),
            pairing,
            fail_fast,
            cmd_rx,
            status: status_tx,
            shared: shared.clone(),
            state: State::new(config.backoff.clone()),
            connections: 0,
            config: Arc::new(config.clone()),
        };
        tokio::spawn(actor.run());
        Self {
            inner: Arc::new(Inner {
                cmd: cmd_tx,
                next_id: AtomicI64::new(1),
                next_token: AtomicU64::new(1),
                status: status_rx,
                shared,
                call_timeout: config.call_timeout,
                event_buffer: config.event_buffer,
            }),
        }
    }

    /// The current connection status.
    pub fn status(&self) -> ConnectionStatus {
        self.inner.status.borrow().clone()
    }

    /// A watch on the connection status, for user interfaces. Intermediate
    /// states may be skipped when they change faster than they are read.
    pub fn status_watch(&self) -> watch::Receiver<ConnectionStatus> {
        self.inner.status.clone()
    }

    /// The connection status as a stream; starts with the current status.
    pub fn status_stream(&self) -> WatchStream<ConnectionStatus> {
        WatchStream::new(self.inner.status.clone())
    }

    /// Waits until connected. Fails once the client has stopped.
    pub async fn wait_connected(&self) -> Result<Arc<Handshake>, ConnectError> {
        let mut rx = self.inner.status.clone();
        let status = rx
            .wait_for(|s| s.is_connected() || s.is_stopped())
            .await
            .map_err(|_| ConnectError::Closed)?
            .clone();
        match status {
            ConnectionStatus::Connected(hs) => Ok(hs),
            _ => Err(self.stop_error().unwrap_or(ConnectError::Closed)),
        }
    }

    /// The handshake of the current connection, when connected.
    pub fn handshake(&self) -> Option<Arc<Handshake>> {
        match &*self.inner.status.borrow() {
            ConnectionStatus::Connected(hs) => Some(hs.clone()),
            _ => None,
        }
    }

    /// Why the client stopped, once it has.
    pub fn stop_error(&self) -> Option<ConnectError> {
        self.inner
            .shared
            .stop_error
            .lock()
            .ok()
            .and_then(|e| e.clone())
    }

    /// The token obtained by redeeming the pairing code, once redeemed.
    pub fn paired_token(&self) -> Option<String> {
        self.inner
            .shared
            .paired_token
            .lock()
            .ok()
            .and_then(|t| t.clone())
    }

    /// Stops the client: outstanding calls fail with [`CallError::Closed`],
    /// subscriptions end and the connection is dropped.
    pub fn close(&self) {
        let _ = self.inner.cmd.send(Command::Close);
    }

    /// Calls method `M` with the default options.
    pub async fn call<M: ClientMethod>(&self, params: M::Params) -> Result<M::Result, CallError> {
        self.call_with::<M>(params, CallOptions::default()).await
    }

    /// Calls method `M`. A mutating call carries an idempotency key (the
    /// one in `params` or `options`, or a generated one) and is sent again
    /// with the same key if the connection drops before its response.
    pub async fn call_with<M: ClientMethod>(
        &self,
        params: M::Params,
        options: CallOptions,
    ) -> Result<M::Result, CallError> {
        let value = serde_json::to_value(&params).map_err(|e| CallError::Encode(e.to_string()))?;
        let result = self
            .call_value(M::NAME, Some(value), M::MUTATING, options)
            .await?;
        serde_json::from_value(result).map_err(|e| CallError::Decode(e.to_string()))
    }

    /// Calls a method by name with untyped params, for a bridge that
    /// forwards requests. Mutating methods (per the protocol's method table)
    /// get an idempotency key like typed calls. Do not send `initialize` or
    /// `auth/pair/redeem` this way: the client handshakes itself.
    pub async fn call_raw(
        &self,
        method: &str,
        params: Option<Value>,
        options: CallOptions,
    ) -> Result<Value, CallError> {
        let mutating = client_method(method).is_some_and(|m| m.mutating);
        self.call_value(method, params, mutating, options).await
    }

    async fn call_value(
        &self,
        method: &str,
        mut params: Option<Value>,
        mutating: bool,
        options: CallOptions,
    ) -> Result<Value, CallError> {
        if mutating {
            ensure_key(&mut params, options.idempotency_key);
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, rx) = oneshot::channel();
        self.inner
            .cmd
            .send(Command::Call {
                id,
                method: method.to_owned(),
                params,
                reply,
            })
            .map_err(|_| self.closed_error())?;
        let mut guard = CancelGuard {
            id,
            cmd: Some(self.inner.cmd.downgrade()),
        };
        let timeout = options.timeout.unwrap_or(self.inner.call_timeout);
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => {
                guard.cmd = None;
                result
            }
            Ok(Err(_)) => {
                guard.cmd = None;
                Err(self.closed_error())
            }
            Err(_) => Err(CallError::Timeout),
        }
    }

    fn closed_error(&self) -> CallError {
        CallError::Closed(
            self.stop_error()
                .map_or_else(|| "client closed".to_owned(), |e| e.to_string()),
        )
    }

    fn token(&self) -> u64 {
        self.inner.next_token.fetch_add(1, Ordering::Relaxed)
    }

    /// Subscribes to a session. Returns once the first `session/subscribe`
    /// result has arrived; it is the subscription's first update. The
    /// subscription is restored after every reconnect with the last `seq`
    /// delivered, and after `sync.lost` or a gap in `seq`.
    pub async fn subscribe_session(
        &self,
        session_id: SessionId,
        options: SubscribeOptions,
    ) -> Result<SessionSubscription, CallError> {
        let token = self.token();
        let (tx, rx) = queue(self.inner.event_buffer, options.after_seq);
        let (reply, reply_rx) = oneshot::channel();
        self.inner
            .cmd
            .send(Command::SubscribeSession {
                session_id: session_id.clone(),
                after_seq: options.after_seq,
                window: options.window,
                token,
                tx,
                reply,
            })
            .map_err(|_| self.closed_error())?;
        // From here the subscription unsubscribes itself if dropped, which
        // covers a timeout or the caller going away.
        let sub = SessionSubscription {
            session_id,
            token,
            rx,
            cmd: self.inner.cmd.downgrade(),
        };
        match tokio::time::timeout(self.inner.call_timeout, reply_rx).await {
            Ok(Ok(Ok(()))) => Ok(sub),
            Ok(Ok(Err(e))) => Err(e),
            Ok(Err(_)) => Err(self.closed_error()),
            Err(_) => Err(CallError::Timeout),
        }
    }

    /// Subscribes to a session and keeps a [`SessionMirror`] of it.
    ///
    /// The mirror starts empty, so it needs a snapshot: `options.after_seq`
    /// is ignored (a replay cannot apply to an empty mirror, which would
    /// then never sync). Only `options.window` is used.
    pub async fn subscribe_mirrored(
        &self,
        session_id: SessionId,
        options: SubscribeOptions,
    ) -> Result<MirroredSession, CallError> {
        let options = SubscribeOptions {
            after_seq: None,
            ..options
        };
        let mirror = SessionMirror::new(session_id.clone());
        let sub = self.subscribe_session(session_id, options).await?;
        Ok(MirroredSession::new(sub, mirror))
    }

    /// Joins the server feed (`server/subscribe`). Returns once subscribed.
    pub async fn subscribe_server(&self) -> Result<ServerFeed, CallError> {
        let token = self.token();
        let (tx, rx) = queue(self.inner.event_buffer, None);
        let (reply, reply_rx) = oneshot::channel();
        self.inner
            .cmd
            .send(Command::SubscribeServer { token, tx, reply })
            .map_err(|_| self.closed_error())?;
        let feed = ServerFeed {
            token,
            rx,
            cmd: self.inner.cmd.downgrade(),
        };
        match tokio::time::timeout(self.inner.call_timeout, reply_rx).await {
            Ok(Ok(Ok(()))) => Ok(feed),
            Ok(Ok(Err(e))) => Err(e),
            Ok(Err(_)) => Err(self.closed_error()),
            Err(_) => Err(CallError::Timeout),
        }
    }

    /// Every notification from now on, unfiltered.
    pub fn notifications(&self) -> Notifications {
        let (tx, rx) = queue(self.inner.event_buffer, None);
        let _ = self.inner.cmd.send(Command::Notifications { tx });
        Notifications { rx }
    }
}

/// Cancels a call when its future is dropped before the response arrives.
struct CancelGuard {
    id: i64,
    cmd: Option<mpsc::WeakUnboundedSender<Command>>,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if let Some(cmd) = self.cmd.take().and_then(|c| c.upgrade()) {
            let _ = cmd.send(Command::Cancel { id: self.id });
        }
    }
}

/// A new idempotency key.
pub(crate) fn new_key() -> String {
    format!("ack_{}", uuid::Uuid::new_v4().simple())
}

/// Puts an idempotency key into mutating params: the caller's override,
/// else the one already there, else a new one.
fn ensure_key(params: &mut Option<Value>, key: Option<String>) {
    // Absent, `null` and `[]` params all mean `{}`.
    let empty = match params {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => a.is_empty(),
        Some(_) => false,
    };
    if empty {
        *params = Some(Value::Object(Map::new()));
    }
    let Some(Value::Object(obj)) = params else {
        return;
    };
    match key {
        Some(k) => {
            obj.insert("idempotency_key".into(), Value::String(k));
        }
        None => {
            if obj.get("idempotency_key").is_none_or(Value::is_null) {
                obj.insert("idempotency_key".into(), Value::String(new_key()));
            }
        }
    }
}
