//! The pump: handles everything the agent sends, in order, and turns the
//! agent's death into one `fatal` event.

use std::sync::Arc;

use ac_driver_api::protocol::DriverError;
use ac_protocol::error::ErrorObject;
use ac_protocol::jsonrpc::Message;
use tokio::sync::mpsc;

use crate::rpc::{Incoming, Waiter};
use crate::state::{Inner, Phase};
use crate::{host, requests, turn, updates};

/// Runs until the agent's output closes or the session is abandoned.
pub(crate) async fn run(inner: Arc<Inner>, mut rx: mpsc::Receiver<Incoming>) {
    while let Some(incoming) = rx.recv().await {
        match incoming {
            Incoming::Closed(why) => {
                closed(&inner, &why).await;
                return;
            }
            Incoming::Message(msg) => {
                let phase = inner.lifecycle.lock().await;
                if *phase == Phase::Dead {
                    continue;
                }
                let ready = matches!(*phase, Phase::Ready | Phase::Closed);
                dispatch(&inner, msg, ready).await;
                let abandoned = *phase == Phase::Ready && inner.emitter.is_dead().await;
                drop(phase);
                if abandoned {
                    // The server dropped the event channel: stop the agent.
                    tracing::debug!("event channel closed; stopping the agent");
                    inner.shutdown();
                    return;
                }
            }
        }
    }
}

async fn dispatch(inner: &Arc<Inner>, msg: Message, ready: bool) {
    match msg {
        Message::Response(r) => match inner.conn.take_waiter(&r.id) {
            Some(Waiter::Call(tx)) => {
                let _ = tx.send(r.outcome);
            }
            Some(Waiter::Prompt(turn_id)) => turn::prompt_done(inner, &turn_id, r.outcome).await,
            None => tracing::debug!("response to an unknown request {:?}", r.id),
        },
        Message::Notification(n) => match n.method.as_str() {
            "session/update" => updates::handle(inner, n.params, ready).await,
            // `elicitation/complete` (URL mode, not advertised), extension
            // notifications and anything newer are ignored.
            other => tracing::debug!("ignoring notification `{other}`"),
        },
        Message::Request(r) => match r.method.as_str() {
            "session/request_permission" => {
                requests::permission(inner, r.id, r.params, ready).await
            }
            "elicitation/create" => requests::elicitation(inner, r.id, r.params, ready).await,
            m if host::serves(m) => host::serve(inner, r),
            other => {
                tracing::debug!("refusing unknown method `{other}`");
                inner
                    .conn
                    .respond(r.id, Err(ErrorObject::method_not_found(other)));
            }
        },
    }
}

/// The agent's output closed: exactly one `fatal` if the session was ready,
/// nothing while opening (`open` fails) or after `close`.
async fn closed(inner: &Arc<Inner>, why: &str) {
    let mut phase = inner.lifecycle.lock().await;
    let was = *phase;
    if matches!(was, Phase::Opening | Phase::Ready) {
        *phase = Phase::Dead;
    }
    // Waiting callers (open, set_config) see the connection closed.
    inner.conn.close();
    if was == Phase::Ready {
        let message = inner.crash_message(why).await;
        {
            let mut st = inner.st();
            st.turn = None;
            st.requests.clear();
        }
        if let Err(e) = inner.emitter.fatal(DriverError::Crashed { message }).await {
            tracing::debug!("fatal not sent: {e}");
        }
    }
    drop(phase);
    host::release_all(inner).await;
}
