//! Answering a command before publishing what it caused.
//!
//! A command that changes the session (`turn/start`, `request/respond`,
//! `turn/interrupt` and the rest) is answered by the actor itself: its
//! response is queued on the caller's connection by the actor, and every
//! event the command produced (session events and server feed events) is
//! held until then. So a client always sees the response before any event
//! its request caused, the way `session/subscribe` already works, however
//! busy the machine is.

use std::sync::Arc;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::{ErrorObject, RpcId, RpcResponse};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;

use super::{Actor, Command};
use crate::conn::outbound::Outbound;

/// The answer to a command, queued on the caller's connection by the
/// actor. The dispatcher gets the outcome back (for idempotency records)
/// and sends nothing itself.
pub(crate) struct Responder {
    out: Arc<Outbound>,
    id: RpcId,
    done: oneshot::Sender<Result<Value, ErrorObject>>,
}

impl Responder {
    /// A responder for request `id` on `out`, and where its outcome
    /// arrives.
    pub(crate) fn new(
        out: Arc<Outbound>,
        id: RpcId,
    ) -> (Self, oneshot::Receiver<Result<Value, ErrorObject>>) {
        let (done, rx) = oneshot::channel();
        (Self { out, id, done }, rx)
    }

    /// Queues the response, then reports the outcome to the dispatcher.
    pub(crate) fn answer<T: Serialize>(self, r: Result<T, ErrorObject>) {
        let r = r
            .and_then(|v| {
                serde_json::to_value(v)
                    .map_err(|e| ErrorObject::internal(format!("cannot encode result: {e}")))
            })
            .and_then(|v| {
                if crate::fit::fits_in_response(&v) {
                    Ok(v)
                } else {
                    Err(ErrorObject::invalid_params(
                        "the result is too large to send in one message; narrow the request",
                    ))
                }
            });
        let response = match &r {
            Ok(v) => RpcResponse::success(self.id, v.clone()),
            Err(e) => RpcResponse::error(Some(self.id), e.clone()),
        };
        self.out.push_response(response);
        let _ = self.done.send(r);
    }
}

/// An event held until the command that caused it is answered.
pub(super) enum Deferred {
    Session(Event),
    Feed(Event),
}

impl Actor {
    /// Answers a command the stopping actor will not run.
    pub(super) fn refuse(&self, cmd: Command) {
        let e = ErrorObject::not_found(self.sid.as_str());
        match cmd {
            Command::Subscribe { sub, rpc_id, .. } => {
                sub.outbound.push_response(ac_protocol::RpcResponse::error(
                    Some(rpc_id),
                    ErrorObject::not_found(self.sid.as_str()),
                ));
            }
            Command::Unsubscribe { .. } => {}
            Command::GetSession { reply } => drop(reply.send(Err(e))),
            Command::WorkflowArchive { reply, .. } | Command::AutoArchive { reply, .. } => {
                drop(reply.send(Err(e)))
            }
            Command::GetItem { reply, .. } => drop(reply.send(Err(e))),
            Command::StartTurn { reply, .. }
            | Command::Steer { reply, .. }
            | Command::Interrupt { reply }
            | Command::Respond { reply, .. }
            | Command::SetConfig { reply, .. }
            | Command::Update { reply, .. }
            | Command::Move { reply, .. }
            | Command::Delete { reply }
            | Command::Fork { reply, .. }
            | Command::Revert { reply, .. }
            | Command::Push { reply, .. }
            | Command::FinishWorkflow { reply, .. }
            | Command::PullRequest { reply, .. } => reply.answer::<()>(Err(e)),
            Command::Shutdown { reply } => drop(reply.send(())),
        }
    }

    /// Starts holding events (for the command about to run).
    pub(super) fn hold_events(&mut self) {
        self.deferred.get_or_insert_with(Vec::new);
    }

    /// Answers a command, then publishes what it caused.
    pub(super) fn answer<T: Serialize>(&mut self, reply: Responder, r: Result<T, ErrorObject>) {
        reply.answer(r);
        self.release_events();
    }

    /// Publishes held events, in order, and stops holding.
    pub(super) fn release_events(&mut self) {
        for d in self.deferred.take().unwrap_or_default() {
            match d {
                Deferred::Session(e) => self.publish(&e),
                Deferred::Feed(e) => self.shared.feed.publish_event(&e),
            }
        }
    }

    /// Publishes a server feed event (held while a command runs).
    pub(super) fn publish_feed(&mut self, payload: EventPayload) {
        let e = Event::server(self.shared.now(), payload);
        match self.deferred.as_mut() {
            Some(d) => d.push(Deferred::Feed(e)),
            None => self.shared.feed.publish_event(&e),
        }
    }
}
