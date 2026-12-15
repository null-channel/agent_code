//! The hub: the live session actors and the server-wide feed
//! (architecture.md section 6).
//!
//! An actor is started the first time a session is used and stops itself
//! when it has been idle for a while with no subscribers. Commands are sent
//! to an actor only while holding the hub's lock, and an actor removes itself
//! under the same lock only when its command queue is empty, so a command is
//! never sent to an actor that is about to stop.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::{ErrorObject, SessionId};
use tokio::sync::{mpsc, oneshot};

use crate::actor::{Actor, Command};
use crate::conn::outbound::Outbound;
use crate::server::Shared;
use crate::services::Clock;
use crate::workflows::Hooks;

/// A connection's id, unique within the server process.
pub type ConnectionId = u64;

/// Why a command was not delivered to a live actor.
pub(crate) enum SendFail {
    /// No actor is live (the command is given back).
    Gone(Box<Command>),
    /// The actor's queue is full (the command is dropped).
    Busy,
}

/// The sending side of a live actor.
pub(crate) struct ActorHandle {
    tx: mpsc::Sender<Command>,
    generation: u64,
}

/// The live session actors.
#[derive(Default)]
pub(crate) struct Hub {
    actors: Mutex<HashMap<SessionId, ActorHandle>>,
    next_generation: AtomicU64,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, HashMap<SessionId, ActorHandle>> {
        self.actors.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A fresh generation number and a command channel holding `capacity`
    /// commands for a new actor.
    pub(crate) fn new_channel(
        &self,
        capacity: usize,
    ) -> (u64, mpsc::Sender<Command>, mpsc::Receiver<Command>) {
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::channel(capacity.max(1));
        (generation, tx, rx)
    }

    /// Registers and starts an actor unless one is already live for its
    /// session. Returns the actor back when one is.
    pub(crate) fn install(
        &self,
        actor: Actor,
        tx: mpsc::Sender<Command>,
    ) -> Result<(), Box<Actor>> {
        let mut map = self.lock();
        if map.contains_key(actor.sid()) {
            return Err(Box::new(actor));
        }
        map.insert(
            actor.sid().clone(),
            ActorHandle {
                tx,
                generation: actor.generation(),
            },
        );
        tokio::spawn(actor.run());
        Ok(())
    }

    /// Sends to the session's actor if one is live. Gives the command back
    /// when none is, and refuses it when the actor's queue is full.
    pub(crate) fn send_live(&self, sid: &SessionId, cmd: Command) -> Result<(), SendFail> {
        let mut map = self.lock();
        let Some(h) = map.get(sid) else {
            return Err(SendFail::Gone(Box::new(cmd)));
        };
        match h.tx.try_send(cmd) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(SendFail::Busy),
            Err(mpsc::error::TrySendError::Closed(c)) => {
                map.remove(sid);
                Err(SendFail::Gone(Box::new(c)))
            }
        }
    }

    /// True when the session has a live actor.
    pub(crate) fn is_live(&self, sid: &SessionId) -> bool {
        self.lock().contains_key(sid)
    }

    /// Removes an actor that wants to stop, but only if no command is
    /// waiting for it. Returns `true` when it was removed.
    pub(crate) fn remove_if_idle(
        &self,
        sid: &SessionId,
        generation: u64,
        rx: &mpsc::Receiver<Command>,
    ) -> bool {
        let mut map = self.lock();
        if !rx.is_empty() {
            return false;
        }
        if map.get(sid).is_some_and(|h| h.generation == generation) {
            map.remove(sid);
        }
        true
    }

    /// Removes an actor that is stopping regardless (deleted session,
    /// shutdown). Commands already queued are answered by the actor.
    pub(crate) fn remove(&self, sid: &SessionId, generation: u64) {
        let mut map = self.lock();
        if map.get(sid).is_some_and(|h| h.generation == generation) {
            map.remove(sid);
        }
    }

    /// The command senders of every live actor.
    pub(crate) fn all(&self) -> Vec<(SessionId, mpsc::Sender<Command>)> {
        self.lock()
            .iter()
            .map(|(k, h)| (k.clone(), h.tx.clone()))
            .collect()
    }
}

/// Sends a command to the session's actor, starting the actor first when
/// none is live. `not_found` when the session does not exist.
pub(crate) async fn send(
    shared: &Arc<Shared>,
    sid: &SessionId,
    mut cmd: Command,
) -> Result<(), ErrorObject> {
    loop {
        match shared.hub.send_live(sid, cmd) {
            Ok(()) => return Ok(()),
            Err(SendFail::Gone(back)) => cmd = *back,
            Err(SendFail::Busy) => {
                return Err(ErrorObject::conflict(
                    "the session is busy with other requests; try again",
                ));
            }
        }
        // Start-up repair may still be changing this session.
        shared.repair.wait(sid).await;
        let (actor, tx) = Actor::load(shared, sid).await?;
        if let Err(actor) = shared.hub.install(actor, tx) {
            // Another caller started one meanwhile; use that.
            drop(actor);
        }
    }
}

/// Sends a command carrying a reply channel and waits for the reply.
pub(crate) async fn call<T>(
    shared: &Arc<Shared>,
    sid: &SessionId,
    make: impl FnOnce(oneshot::Sender<Result<T, ErrorObject>>) -> Command,
) -> Result<T, ErrorObject> {
    let (tx, rx) = oneshot::channel();
    send(shared, sid, make(tx)).await?;
    rx.await
        .map_err(|_| ErrorObject::internal("the session stopped before answering"))?
}

/// The server-wide feed: `session.*`, `agent.changed` and `project.changed`
/// for connections that called `server/subscribe`.
pub(crate) struct Feed {
    subscribers: Mutex<HashMap<ConnectionId, Arc<Outbound>>>,
    clock: Arc<dyn Clock>,
    pub(crate) hooks: Hooks,
}

impl Feed {
    /// A feed whose events are timestamped by `clock`.
    pub(crate) fn new(clock: Arc<dyn Clock>, hooks: Hooks) -> Self {
        Self {
            subscribers: Mutex::default(),
            clock,
            hooks,
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<ConnectionId, Arc<Outbound>>> {
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe(&self, conn: ConnectionId, out: Arc<Outbound>) {
        self.lock().insert(conn, out);
    }

    pub(crate) fn unsubscribe(&self, conn: ConnectionId) {
        self.lock().remove(&conn);
    }

    /// Sends a server-scope event to every subscriber.
    pub(crate) fn publish(&self, payload: EventPayload) {
        self.publish_event(&Event::server(self.clock.now(), payload));
    }

    /// Sends a server-scope event made earlier (held by an actor until the
    /// command that caused it was answered).
    pub(crate) fn publish_event(&self, event: &Event) {
        self.hooks.dispatch(event, None);
        self.broadcast(event);
    }

    /// Workflow commands run on the server that owns the event.
    pub(crate) fn publish_relayed(&self, payload: EventPayload) {
        self.broadcast(&Event::server(self.clock.now(), payload));
    }

    fn broadcast(&self, event: &Event) {
        let mut map = self.lock();
        map.retain(|_, out| out.push_server_event(event));
    }
}
