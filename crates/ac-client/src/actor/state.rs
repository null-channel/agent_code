//! The connection task's bookkeeping: calls in flight, subscriptions and
//! fan-out. Synchronous: handlers queue outgoing messages in an outbox that
//! the task sends.

use std::collections::{BTreeMap, HashMap};

use ac_protocol::events::EVENT_METHOD;
use ac_protocol::jsonrpc::{Message, RpcId, RpcNotification, RpcRequest, RpcResponse};
use ac_protocol::methods::names;
use ac_protocol::sync::{SessionSubscribeParams, SessionUnsubscribeParams, SubscribeWindow};
use ac_protocol::{ErrorObject, SessionId};
use serde_json::Value;
use tokio::sync::mpsc;

use super::routing::{Incoming, Route, route_live};
use crate::command::{CallReply, Command, SubscribeReply};
use crate::error::CallError;
use crate::subscription::{ServerFeedUpdate, SessionUpdate};

/// One request this client has made and not yet had answered.
struct Call {
    method: String,
    params: Option<Value>,
    /// Sent on the current connection.
    sent: bool,
    kind: CallKind,
}

/// Who wants a call's response.
enum CallKind {
    /// A caller; retried after a reconnect.
    User(CallReply),
    /// `session/subscribe` for a tracked session.
    Subscribe(SessionId),
    /// `server/subscribe` for the feed.
    ServerSubscribe,
    /// A keepalive `ping`.
    Ping,
    /// Nobody: fire and forget (`*/unsubscribe`).
    Ignore,
}

/// Where a session subscription stands on the current connection.
pub(super) enum Phase {
    /// Not connected; resubscribes on the next connection.
    Idle,
    /// `session/subscribe` is in flight. Events for the session that arrive
    /// meanwhile are held and filtered against its result.
    Subscribing { call: i64, held: Vec<Incoming> },
    /// Subscribed; events flow.
    Live,
}

/// A tracked session subscription.
pub(super) struct Sub {
    pub(super) token: u64,
    pub(super) tx: mpsc::UnboundedSender<SessionUpdate>,
    /// The last `seq` delivered (or the `after_seq` asked for).
    pub(super) last_seq: Option<u64>,
    pub(super) window: Option<SubscribeWindow>,
    pub(super) phase: Phase,
    /// The subscriber waiting for the first result.
    pub(super) first: Option<SubscribeReply>,
}

/// The wire state of the server feed.
#[derive(Default)]
struct ServerFeedState {
    subscribers: Vec<(u64, mpsc::UnboundedSender<ServerFeedUpdate>)>,
    waiting: Vec<(u64, mpsc::UnboundedSender<ServerFeedUpdate>, SubscribeReply)>,
    /// `Some(call)` while `server/subscribe` is in flight.
    pending: Option<i64>,
    live: bool,
}

/// Everything the connection task tracks between messages.
#[derive(Default)]
pub(crate) struct State {
    next_internal: i64,
    calls: BTreeMap<i64, Call>,
    pub(super) sessions: HashMap<SessionId, Sub>,
    server: ServerFeedState,
    raw: Vec<mpsc::UnboundedSender<RpcNotification>>,
    connected: bool,
    outbox: Vec<Message>,
    /// Set by `Command::Close`.
    pub(crate) closed: bool,
    /// The keepalive ping in flight, if any.
    pub(crate) ping: Option<i64>,
}

impl State {
    /// Internal calls use negative ids; callers' ids are positive.
    fn internal_id(&mut self) -> i64 {
        self.next_internal -= 1;
        self.next_internal
    }

    fn add_call(&mut self, id: i64, method: &str, params: Option<Value>, kind: CallKind) {
        self.calls.insert(
            id,
            Call {
                method: method.to_owned(),
                params,
                sent: false,
                kind,
            },
        );
    }

    fn internal_call<P: serde::Serialize>(
        &mut self,
        method: &str,
        params: &P,
        kind: CallKind,
    ) -> i64 {
        let id = self.internal_id();
        let params = serde_json::to_value(params).ok();
        self.add_call(id, method, params, kind);
        id
    }

    /// Takes what should be sent now: queued messages, then every call not
    /// yet sent on this connection, in id order. Empty while disconnected.
    pub(crate) fn take_outbox(&mut self) -> Vec<Message> {
        if !self.connected {
            self.outbox.clear();
            return Vec::new();
        }
        let mut out = std::mem::take(&mut self.outbox);
        for (id, call) in self.calls.iter_mut().filter(|(_, c)| !c.sent) {
            call.sent = true;
            out.push(Message::Request(RpcRequest::new(
                RpcId::Number(*id),
                call.method.clone(),
                call.params.clone(),
            )));
        }
        out
    }

    /// A connection is up: resubscribe every session and the server feed.
    /// Callers' calls that were not answered are sent again by
    /// [`State::take_outbox`].
    pub(crate) fn on_connected(&mut self) {
        self.connected = true;
        let ids: Vec<SessionId> = self.sessions.keys().cloned().collect();
        for id in ids {
            self.subscribe_session(&id);
        }
        if !self.server.subscribers.is_empty() || !self.server.waiting.is_empty() {
            self.subscribe_server();
        }
    }

    /// The connection is gone. Internal calls are dropped (they are reissued
    /// on reconnect); callers' calls wait to be sent again.
    pub(crate) fn on_disconnected(&mut self) {
        self.connected = false;
        self.outbox.clear();
        self.ping = None;
        self.calls
            .retain(|_, c| matches!(c.kind, CallKind::User(_)));
        for call in self.calls.values_mut() {
            call.sent = false;
        }
        for sub in self.sessions.values_mut() {
            sub.phase = Phase::Idle;
        }
        self.server.pending = None;
        self.server.live = false;
    }

    /// Sends `session/subscribe` for a tracked session.
    pub(super) fn subscribe_session(&mut self, session_id: &SessionId) {
        if !self.connected {
            return;
        }
        let Some(sub) = self.sessions.get(session_id) else {
            return;
        };
        let params = SessionSubscribeParams {
            session_id: session_id.clone(),
            after_seq: sub.last_seq,
            window: sub.window.clone(),
        };
        let call = self.internal_call(
            names::SESSION_SUBSCRIBE,
            &params,
            CallKind::Subscribe(session_id.clone()),
        );
        if let Some(sub) = self.sessions.get_mut(session_id) {
            sub.phase = Phase::Subscribing {
                call,
                held: Vec::new(),
            };
        }
    }

    fn subscribe_server(&mut self) {
        if !self.connected || self.server.pending.is_some() {
            return;
        }
        let call = self.internal_call(
            names::SERVER_SUBSCRIBE,
            &serde_json::json!({}),
            CallKind::ServerSubscribe,
        );
        self.server.pending = Some(call);
    }

    /// Sends a keepalive `ping`.
    pub(crate) fn send_ping(&mut self) {
        let id = self.internal_call(names::PING, &serde_json::json!({}), CallKind::Ping);
        self.ping = Some(id);
    }

    /// Handles a command from a handle.
    pub(crate) fn handle_command(&mut self, cmd: Command) {
        match cmd {
            Command::Call {
                id,
                method,
                params,
                reply,
            } => {
                if self.closed {
                    let _ = reply.send(Err(CallError::Closed("client closed".into())));
                } else {
                    self.add_call(id, &method, params, CallKind::User(reply));
                }
            }
            Command::Cancel { id } => {
                if self
                    .calls
                    .get(&id)
                    .is_some_and(|c| matches!(c.kind, CallKind::User(_)))
                {
                    self.calls.remove(&id);
                }
            }
            Command::SubscribeSession {
                session_id,
                after_seq,
                window,
                token,
                tx,
                reply,
            } => {
                if self
                    .sessions
                    .get(&session_id)
                    .is_some_and(|s| !s.tx.is_closed())
                {
                    let _ = reply.send(Err(CallError::AlreadySubscribed));
                    return;
                }
                self.sessions.insert(
                    session_id.clone(),
                    Sub {
                        token,
                        tx,
                        last_seq: after_seq,
                        window,
                        phase: Phase::Idle,
                        first: Some(reply),
                    },
                );
                self.subscribe_session(&session_id);
            }
            Command::UnsubscribeSession { session_id, token } => {
                if self
                    .sessions
                    .get(&session_id)
                    .is_some_and(|s| s.token == token)
                {
                    self.sessions.remove(&session_id);
                    if self.connected {
                        let params = SessionUnsubscribeParams { session_id };
                        self.internal_call(names::SESSION_UNSUBSCRIBE, &params, CallKind::Ignore);
                    }
                }
            }
            Command::SubscribeServer { token, tx, reply } => {
                if self.server.live {
                    let _ = tx.send(ServerFeedUpdate::Subscribed);
                    self.server.subscribers.push((token, tx));
                    let _ = reply.send(Ok(()));
                } else {
                    self.server.waiting.push((token, tx, reply));
                    self.subscribe_server();
                }
            }
            Command::UnsubscribeServer { token } => {
                self.server.subscribers.retain(|(t, _)| *t != token);
                self.server.waiting.retain(|(t, _, _)| *t != token);
                if self.server.subscribers.is_empty()
                    && self.server.waiting.is_empty()
                    && (self.server.live || self.server.pending.is_some())
                {
                    self.server.live = false;
                    self.server.pending = None;
                    if self.connected {
                        self.internal_call(
                            names::SERVER_UNSUBSCRIBE,
                            &serde_json::json!({}),
                            CallKind::Ignore,
                        );
                    }
                }
            }
            Command::Notifications { tx } => self.raw.push(tx),
            Command::Close => self.closed = true,
        }
    }

    /// Handles a message from the server.
    pub(crate) fn handle_message(&mut self, msg: Message) {
        match msg {
            Message::Response(resp) => self.on_response(resp),
            Message::Notification(n) => self.on_notification(n),
            Message::Request(req) => {
                // Version 1 defines no server-to-client requests.
                let err = ErrorObject::method_not_found(&req.method);
                self.outbox
                    .push(Message::Response(RpcResponse::error(Some(req.id), err)));
            }
        }
    }

    fn on_response(&mut self, resp: RpcResponse) {
        let Some(RpcId::Number(id)) = resp.id else {
            tracing::debug!(id = ?resp.id, "response with an id this client never uses");
            return;
        };
        let Some(call) = self.calls.remove(&id) else {
            return; // cancelled, or from an earlier connection
        };
        match call.kind {
            CallKind::User(reply) => {
                let _ = reply.send(resp.outcome.map_err(CallError::Rpc));
            }
            CallKind::Subscribe(session_id) => {
                self.on_session_subscribed(&session_id, id, resp.outcome)
            }
            CallKind::ServerSubscribe => self.on_server_subscribed(id, resp.outcome),
            CallKind::Ping => {
                if self.ping == Some(id) {
                    self.ping = None;
                }
            }
            CallKind::Ignore => {}
        }
    }

    fn on_server_subscribed(&mut self, id: i64, outcome: Result<Value, ErrorObject>) {
        if self.server.pending != Some(id) {
            return;
        }
        self.server.pending = None;
        match outcome {
            Ok(_) => {
                self.server.live = true;
                for (token, tx, reply) in std::mem::take(&mut self.server.waiting) {
                    let _ = reply.send(Ok(()));
                    self.server.subscribers.push((token, tx));
                }
                self.server
                    .subscribers
                    .retain(|(_, tx)| tx.send(ServerFeedUpdate::Subscribed).is_ok());
            }
            Err(e) => {
                for (_, _, reply) in std::mem::take(&mut self.server.waiting) {
                    let _ = reply.send(Err(CallError::Rpc(e.clone())));
                }
                for (_, tx) in std::mem::take(&mut self.server.subscribers) {
                    let _ = tx.send(ServerFeedUpdate::Ended(CallError::Rpc(e.clone())));
                }
            }
        }
    }

    fn on_notification(&mut self, n: RpcNotification) {
        self.raw.retain(|tx| tx.send(n.clone()).is_ok());
        if n.method != EVENT_METHOD {
            return;
        }
        match Incoming::parse(n.params) {
            Incoming::Parsed(ev) if ev.session_id.is_none() => {
                self.server
                    .subscribers
                    .retain(|(_, tx)| tx.send(ServerFeedUpdate::Event(ev.clone())).is_ok());
            }
            incoming => {
                let Some(session_id) = incoming.session_id().cloned() else {
                    tracing::debug!("unreadable event without a session");
                    return;
                };
                self.on_session_event(&session_id, incoming);
            }
        }
    }

    fn on_session_event(&mut self, session_id: &SessionId, incoming: Incoming) {
        let Some(sub) = self.sessions.get_mut(session_id) else {
            return;
        };
        match &mut sub.phase {
            Phase::Idle => {}
            Phase::Subscribing { held, .. } => held.push(incoming),
            Phase::Live => {
                if route_live(sub, incoming) == Route::Resubscribe {
                    self.subscribe_session(session_id);
                }
            }
        }
    }

    /// Fails every outstanding call and ends every stream.
    pub(crate) fn shut_down(&mut self, reason: &str) {
        self.connected = false;
        let err = || CallError::Closed(reason.to_owned());
        for (_, call) in std::mem::take(&mut self.calls) {
            if let CallKind::User(reply) = call.kind {
                let _ = reply.send(Err(err()));
            }
        }
        for (_, mut sub) in self.sessions.drain() {
            match sub.first.take() {
                Some(first) => {
                    let _ = first.send(Err(err()));
                }
                None => {
                    let _ = sub.tx.send(SessionUpdate::Ended(err()));
                }
            }
        }
        for (_, _, reply) in std::mem::take(&mut self.server.waiting) {
            let _ = reply.send(Err(err()));
        }
        for (_, tx) in std::mem::take(&mut self.server.subscribers) {
            let _ = tx.send(ServerFeedUpdate::Ended(err()));
        }
        self.raw.clear();
    }
}
