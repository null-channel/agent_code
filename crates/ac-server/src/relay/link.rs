//! A link: this server's one connection to a machine's server, as a
//! client of it. Requests get ids from a counter and wait in a pending
//! map; the machine's messages are read by one task ([`super::reader`]),
//! which settles each response in the order it arrived, between the events
//! around it.
//!
//! A response to a call passed on for a client is queued on that client's
//! connection by the reader itself, so it reaches the client before any
//! event the call caused (the machine sends them in that order, and the
//! reader keeps it).

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::{ErrorObject, MachineId, Message, RpcId, RpcRequest, SessionId};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::conn::outbound::Outbound;
use crate::hub::ConnectionId;

/// What the reader applies a list's answer to, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    /// `project/list`: replaces the machine's projects.
    Projects,
    /// A page of `session/list`; the first replaces the machine's sessions.
    Sessions { first: bool },
}

/// Who waits for a response.
pub(crate) enum Pending {
    /// The relay itself.
    Internal(oneshot::Sender<Result<Value, ErrorObject>>),
    /// The relay, after the reader applied the answer to the machine's
    /// lists.
    List(ListKind, oneshot::Sender<Result<Value, ErrorObject>>),
    /// Nobody (`session/unsubscribe` when the last receiver left).
    Ignored,
    /// A client's call, passed on: the reader queues the answer on the
    /// client's connection, then says so.
    Forward(Asker),
    /// A client's `session/subscribe`: the reader queues the answer and
    /// makes the connection a receiver of the session's events.
    Subscribe(SessionId, Asker),
}

/// A client connection waiting for an answer.
pub(crate) struct Asker {
    pub conn: ConnectionId,
    pub out: Arc<Outbound>,
    pub id: RpcId,
    pub done: oneshot::Sender<()>,
}

/// One connection to a machine's server.
pub(crate) struct Link {
    machine: MachineId,
    tx: mpsc::UnboundedSender<Message>,
    /// `None` once closed: nothing more is accepted.
    pending: Mutex<Option<HashMap<i64, Pending>>>,
    next: AtomicI64,
}

impl Link {
    pub(crate) fn new(machine: MachineId, tx: mpsc::UnboundedSender<Message>) -> Arc<Self> {
        Arc::new(Self {
            machine,
            tx,
            pending: Mutex::new(Some(HashMap::new())),
            next: AtomicI64::new(0),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<HashMap<i64, Pending>>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends a request; `waiter` is settled by the reader. On a closed link
    /// the waiter is given back.
    pub(crate) fn send(&self, method: &str, params: Value, waiter: Pending) -> Result<(), Pending> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut map = self.lock();
            let Some(map) = map.as_mut() else {
                return Err(waiter);
            };
            map.insert(id, waiter);
        }
        let req = RpcRequest::new(RpcId::Number(id), method, Some(params));
        if self.tx.send(Message::Request(req)).is_err() {
            return Err(self.take(&RpcId::Number(id)).unwrap_or(Pending::Ignored));
        }
        Ok(())
    }

    /// A call for the relay's own use: its result, `unavailable` when the
    /// link is lost first.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, ErrorObject> {
        let (tx, rx) = oneshot::channel();
        self.send(method, params, Pending::Internal(tx))
            .map_err(|_| self.unavailable())?;
        rx.await.map_err(|_| self.unavailable())?
    }

    /// A list call whose answer the reader applies first.
    pub(crate) async fn sync(
        &self,
        what: ListKind,
        method: &str,
        params: Value,
    ) -> Result<Value, ErrorObject> {
        let (tx, rx) = oneshot::channel();
        self.send(method, params, Pending::List(what, tx))
            .map_err(|_| self.unavailable())?;
        rx.await.map_err(|_| self.unavailable())?
    }

    /// Takes the waiter of a response.
    pub(crate) fn take(&self, id: &RpcId) -> Option<Pending> {
        let RpcId::Number(n) = id else { return None };
        self.lock().as_mut().and_then(|m| m.remove(n))
    }

    /// `unavailable` for this link's machine.
    pub(crate) fn unavailable(&self) -> ErrorObject {
        ErrorObject::unavailable(self.machine.as_str())
    }

    /// Closes the link: every waiter fails with `unavailable` (a client
    /// gets it on its connection), and nothing more is accepted.
    pub(crate) fn close(&self) {
        let Some(map) = self.lock().take() else {
            return;
        };
        for (_, p) in map {
            fail(p, self.unavailable());
        }
    }

    /// Fails every waiter with `unavailable` and keeps the link open: the
    /// bridge on the machine lost its server and will reconnect to it.
    pub(crate) fn fail_pending(&self) {
        let waiting: Vec<Pending> = match self.lock().as_mut() {
            Some(map) => map.drain().map(|(_, p)| p).collect(),
            None => return,
        };
        for p in waiting {
            fail(p, self.unavailable());
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.lock().is_none()
    }
}

/// Settles a waiter with an error.
pub(crate) fn fail(p: Pending, e: ErrorObject) {
    match p {
        Pending::Internal(tx) | Pending::List(_, tx) => {
            let _ = tx.send(Err(e));
        }
        Pending::Ignored => {}
        Pending::Forward(a) | Pending::Subscribe(_, a) => {
            a.out
                .push_response(ac_protocol::RpcResponse::error(Some(a.id), e));
            let _ = a.done.send(());
        }
    }
}
