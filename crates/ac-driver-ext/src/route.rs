//! Per-session event forwarding.
//!
//! The process's reader task routes each `driver/event` to the session's
//! unbounded queue without waiting, so one session whose event channel is
//! full never stalls the others. A forwarder task per session moves the
//! queue into the session's bounded [`EventSender`] in order and enforces
//! the session rules the host is responsible for:
//!
//! - Until `session/open` has answered, events are held. Then `ready` goes
//!   first: the driver's own, or one built from the open result when the
//!   driver sent none. A failed open drops what was held, so a failed open
//!   sends nothing.
//! - A later `ready` is dropped (it is sent exactly once).
//! - When the process dies, the session gets exactly one `fatal`, and
//!   nothing after a `fatal` (its own or the driver's) is forwarded.
//! - A barrier answers once everything queued before it has been sent, so a
//!   method returns only after the events the driver wrote before its
//!   answer are in the channel (`turn_started` before `start_turn` returns,
//!   nothing after `close` returns).

use std::sync::{Arc, Mutex, MutexGuard};

use ac_driver_api::EventSender;
use ac_protocol::driver::{DriverError, DriverEvent, FatalEvent, ReadyEvent};
use ac_protocol::model::Capabilities;
use tokio::sync::{mpsc, oneshot};

/// A message on a session's queue.
pub(crate) enum RouteMsg {
    /// An event from the driver.
    Event(Box<DriverEvent>),
    /// The process died or hung: send one `fatal` if none was sent.
    Crashed(String),
    /// `session/open` succeeded: send `ready` (the held one or this one),
    /// then everything held, then answer.
    Opened {
        ready: Box<ReadyEvent>,
        ack: oneshot::Sender<()>,
    },
    /// Answer once everything before it has been sent.
    Barrier(oneshot::Sender<()>),
    /// Answer once everything before it has been sent, then stop.
    Close(oneshot::Sender<()>),
}

pub(crate) type RouteTx = mpsc::UnboundedSender<RouteMsg>;

/// State shared by a session's handle and its forwarder.
#[derive(Default)]
pub(crate) struct SessionState {
    inner: Mutex<StateInner>,
}

#[derive(Default)]
struct StateInner {
    caps: Capabilities,
    /// Set once a `fatal` was sent (or the process died while opening).
    dead: Option<DriverError>,
    /// Set when the session is dropped (or its open is abandoned): nothing
    /// more is sent on its channel, even events already queued.
    abandoned: bool,
}

impl SessionState {
    fn lock(&self) -> MutexGuard<'_, StateInner> {
        // A poisoned lock only means a panic elsewhere; the data is plain.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn caps(&self) -> Capabilities {
        self.lock().caps.clone()
    }

    pub(crate) fn set_caps(&self, caps: Capabilities) {
        self.lock().caps = caps;
    }

    /// The error a call gets once the session is dead.
    pub(crate) fn dead(&self) -> Option<DriverError> {
        self.lock().dead.clone()
    }

    /// Stops the forwarder from sending anything more, including events
    /// already queued.
    pub(crate) fn abandon(&self) {
        self.lock().abandoned = true;
    }

    fn abandoned(&self) -> bool {
        self.lock().abandoned
    }

    fn mark_dead(&self, error: DriverError) -> bool {
        let mut g = self.lock();
        if g.dead.is_some() {
            return false;
        }
        g.dead = Some(error);
        true
    }
}

/// Starts the forwarder for one session.
pub(crate) fn spawn_forwarder(
    session_id: String,
    rx: mpsc::UnboundedReceiver<RouteMsg>,
    events: EventSender,
    state: Arc<SessionState>,
) {
    let f = Forwarder {
        session_id,
        events,
        state,
        opening: true,
        held: Vec::new(),
        crashed_while_opening: None,
        abandoned: false,
    };
    tokio::spawn(f.run(rx));
}

struct Forwarder {
    session_id: String,
    events: EventSender,
    state: Arc<SessionState>,
    opening: bool,
    held: Vec<DriverEvent>,
    crashed_while_opening: Option<String>,
    abandoned: bool,
}

impl Forwarder {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<RouteMsg>) {
        while let Some(msg) = rx.recv().await {
            match msg {
                RouteMsg::Event(e) if self.opening => self.held.push(*e),
                RouteMsg::Event(e) => self.forward(*e).await,
                RouteMsg::Crashed(reason) if self.opening => {
                    self.crashed_while_opening = Some(reason);
                }
                RouteMsg::Crashed(reason) => self.crashed(reason).await,
                RouteMsg::Opened { ready, ack } => {
                    self.opened(ready).await;
                    let _ = ack.send(());
                }
                RouteMsg::Barrier(ack) => {
                    let _ = ack.send(());
                }
                RouteMsg::Close(ack) => {
                    let _ = ack.send(());
                    return;
                }
            }
        }
    }

    async fn opened(&mut self, fallback: Box<ReadyEvent>) {
        self.opening = false;
        let mut held = std::mem::take(&mut self.held);
        let ready = match held.iter().position(|e| matches!(e, DriverEvent::Ready(_))) {
            Some(i) => held.remove(i),
            None => DriverEvent::Ready(*fallback),
        };
        if let DriverEvent::Ready(r) = &ready
            && let Some(caps) = &r.capabilities
        {
            self.state.set_caps(caps.clone());
        }
        self.send(ready).await;
        for e in held {
            self.forward(e).await;
        }
        if let Some(reason) = self.crashed_while_opening.take() {
            self.crashed(reason).await;
        }
    }

    async fn crashed(&mut self, reason: String) {
        let error = DriverError::Crashed { message: reason };
        if self.state.mark_dead(error.clone()) {
            self.send(DriverEvent::Fatal(FatalEvent { error })).await;
        }
    }

    async fn forward(&mut self, event: DriverEvent) {
        if self.state.dead().is_some() {
            tracing::debug!(session = %self.session_id, "event after `fatal` dropped");
            return;
        }
        match &event {
            DriverEvent::Ready(_) => {
                tracing::warn!(session = %self.session_id, "driver sent a second `ready`; dropped");
                return;
            }
            DriverEvent::ConfigChanged(c) => {
                if let Some(caps) = &c.capabilities {
                    self.state.set_caps(caps.clone());
                }
            }
            DriverEvent::Fatal(f) => {
                self.state.mark_dead(f.error.clone());
            }
            _ => {}
        }
        self.send(event).await;
    }

    async fn send(&mut self, event: DriverEvent) {
        if self.abandoned || self.state.abandoned() {
            return;
        }
        if self.events.send(event).await.is_err() {
            // The server dropped the receiver: the session is abandoned.
            tracing::debug!(session = %self.session_id, "event receiver dropped");
            self.abandoned = true;
        }
    }
}
