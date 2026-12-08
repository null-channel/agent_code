//! The one task that reads a machine's messages, strictly in the order they
//! arrive: responses (settled here, a client's answer queued on its
//! connection), session events (passed to the session's receivers), the
//! machine's server feed ([`super::feed`]), and the stdio bridge's
//! `bridge/status`.
//!
//! Because one task does all of it, a client's subscribe answer is queued
//! before every event the machine sent after it, and a passed-on call's
//! answer before every event the call caused.

use std::sync::{Arc, Weak};

use ac_protocol::bridge::{BRIDGE_STATUS_METHOD, BridgeState, BridgeStatusParams};
use ac_protocol::events::{EVENT_METHOD, Event, EventPayload, EventScope, ItemUpdatedData};
use ac_protocol::methods::{ProjectListResult, SessionListResult};
use ac_protocol::model::{Item, ItemPatch, MachineStatus, SessionSummary};
use ac_protocol::{ErrorObject, Message, RpcNotification, RpcResponse, SessionId};
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::connector::TransportError;
use super::link::{Asker, Link, ListKind, Pending};
use super::machine::{Handle, Receiver, sync_lost};
use crate::conn::outbound::Pushed;
use crate::server::Shared;

/// What the reader tells the connection task.
#[derive(Debug)]
pub(crate) enum Signal {
    /// The bridge on the machine reached its server again (and repeated
    /// the handshake itself): list again and resubscribe.
    Up,
}

/// Reads until the connection ends; returns why it ended.
pub(crate) async fn read(
    weak: Weak<Shared>,
    handle: Arc<Handle>,
    link: Arc<Link>,
    mut incoming: BoxStream<'static, Result<ac_protocol::Message, TransportError>>,
    signals: mpsc::UnboundedSender<Signal>,
) -> String {
    let mut down = false;
    while let Some(item) = incoming.next().await {
        let msg = match item {
            Ok(m) => m,
            Err(e) => return e.to_string(),
        };
        let Some(shared) = weak.upgrade() else {
            return "the server stopped".to_owned();
        };
        match msg {
            Message::Response(r) => response(&shared, &handle, &link, r).await,
            Message::Notification(n) if n.method == EVENT_METHOD => {
                event(&shared, &handle, &link, n).await;
            }
            Message::Notification(n) if n.method == BRIDGE_STATUS_METHOD => {
                bridge(&shared, &handle, &link, n, &mut down, &signals);
            }
            // The server sends no requests in version 1.
            Message::Notification(_) | Message::Request(_) => {}
        }
    }
    "the connection closed".to_owned()
}

async fn response(shared: &Arc<Shared>, handle: &Arc<Handle>, link: &Link, r: RpcResponse) {
    let Some(waiter) = r.id.as_ref().and_then(|id| link.take(id)) else {
        return;
    };
    match waiter {
        Pending::Internal(tx) => {
            let _ = tx.send(r.outcome);
        }
        Pending::List(kind, tx) => {
            if let Ok(v) = &r.outcome {
                apply_list(handle, kind, v);
            }
            let _ = tx.send(r.outcome);
        }
        Pending::Ignored => {}
        Pending::Forward(a) => {
            let outcome = match r.outcome {
                Ok(v) => Ok(super::feed::adopt(shared, handle, v).await),
                Err(e) => Err(e),
            };
            a.out.push_response(RpcResponse {
                id: Some(a.id),
                outcome,
            });
            let _ = a.done.send(());
        }
        Pending::Subscribe(sid, a) => subscribed(shared, handle, link, sid, a, r.outcome),
    }
}

/// Applies a list's answer to the machine's lists. Projects on a machine
/// of the machine's own are hidden (one hop).
fn apply_list(handle: &Handle, kind: ListKind, v: &Value) {
    let mut st = handle.lock();
    match kind {
        ListKind::Projects => {
            let Ok(list) = serde_json::from_value::<ProjectListResult>(v.clone()) else {
                tracing::warn!(machine = %handle.id, "a machine's project list did not parse");
                return;
            };
            st.projects.clear();
            st.hidden.clear();
            for mut p in list.projects {
                if p.machine_id.is_some() {
                    st.hidden.insert(p.id);
                } else {
                    p.machine_id = Some(handle.id.clone());
                    st.projects.insert(p.id.clone(), p);
                }
            }
        }
        ListKind::Sessions { first } => {
            let Ok(page) = serde_json::from_value::<SessionListResult>(v.clone()) else {
                tracing::warn!(machine = %handle.id, "a machine's session list did not parse");
                return;
            };
            if first {
                st.sessions.clear();
            }
            for s in page.items {
                st.sessions.insert(s.id.clone(), s);
            }
        }
    }
}

/// A passed-on subscribe was answered. The asking connection gets the
/// answer and becomes a receiver, at this point in the order.
///
/// The machine sees one subscriber, this server, and starts its stream
/// again for every subscribe: events it had queued for this server and not
/// yet sent are dropped then. A receiver that was already watching may so
/// miss some. Those that missed durable events (their last `seq` is behind
/// the answer's) get `sync.lost` and resubscribe; the others get the
/// answer's in-progress items as `item.updated` with their complete body,
/// which covers any dropped delta.
fn subscribed(
    shared: &Shared,
    handle: &Handle,
    link: &Link,
    sid: SessionId,
    a: Asker,
    outcome: Result<Value, ErrorObject>,
) {
    let mut st = handle.lock();
    if let Some(n) = st.subscribing.get_mut(&sid) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            st.subscribing.remove(&sid);
        }
    }
    let v = match outcome {
        Ok(v) => v,
        Err(e) => {
            a.out.push_response(RpcResponse::error(Some(a.id), e));
            let _ = a.done.send(());
            let idle = !st.receivers.contains_key(&sid) && !st.subscribing.contains_key(&sid);
            drop(st);
            if idle {
                unsubscribe(link, &sid);
            }
            return;
        }
    };
    let last = v.get("last_seq").and_then(Value::as_u64).unwrap_or(0);
    let in_flight: Vec<Item> = v
        .get("in_flight")
        .cloned()
        .and_then(|i| serde_json::from_value(i).ok())
        .unwrap_or_default();
    let now = shared.now();
    if let Some(list) = st.receivers.get_mut(&sid) {
        list.retain(|r| {
            if r.conn == a.conn {
                return false;
            }
            if r.last_seq < last {
                r.out
                    .push_session_event(&sync_lost(&sid, now, "events were missed"));
                return false;
            }
            in_flight.iter().all(|item| {
                let e = Event::ephemeral(
                    sid.clone(),
                    now,
                    EventPayload::ItemUpdated(ItemUpdatedData {
                        item_id: item.id.clone(),
                        patch: ItemPatch {
                            status: Some(item.status.clone()),
                            body: Some(item.body.clone()),
                        },
                    }),
                );
                r.out.push_session_event(&e) == Pushed::Queued
            })
        });
    }
    a.out.reset_session(&sid);
    a.out.push_response(RpcResponse::success(a.id, v));
    st.receivers.entry(sid).or_default().push(Receiver {
        conn: a.conn,
        out: a.out,
        last_seq: last,
    });
    let _ = a.done.send(());
}

/// Tells the machine this server no longer wants a session's events.
pub(crate) fn unsubscribe(link: &Link, sid: &SessionId) {
    let _ = link.send(
        ac_protocol::methods::names::SESSION_UNSUBSCRIBE,
        json!({ "session_id": sid }),
        Pending::Ignored,
    );
}

async fn event(shared: &Arc<Shared>, handle: &Arc<Handle>, link: &Link, n: RpcNotification) {
    let Some(e) = n
        .params
        .and_then(|p| serde_json::from_value::<Event>(p).ok())
    else {
        return;
    };
    match e.scope {
        EventScope::Session => {
            let idle = {
                let mut st = handle.lock();
                st.fan_out(&e)
            };
            if idle && let Some(sid) = &e.session_id {
                unsubscribe(link, sid);
            }
        }
        EventScope::Server => super::feed::server_event(shared, handle, e).await,
        _ => {}
    }
}

/// `bridge/status` from `agentcode connect --stdio` on the machine:
/// `disconnected` is a loss (its server's subscriptions are gone), a later
/// `connected` a reconnect.
fn bridge(
    shared: &Arc<Shared>,
    handle: &Handle,
    link: &Link,
    n: RpcNotification,
    down: &mut bool,
    signals: &mpsc::UnboundedSender<Signal>,
) {
    let Some(p) = n
        .params
        .and_then(|p| serde_json::from_value::<BridgeStatusParams>(p).ok())
    else {
        return;
    };
    match p.state {
        BridgeState::Disconnected if !*down => {
            *down = true;
            let why = p
                .message
                .unwrap_or_else(|| "the machine's server is not reachable".to_owned());
            super::supervisor::lose(shared, handle, Some(link), &why);
        }
        BridgeState::Connected if *down => {
            *down = false;
            let _ = signals.send(Signal::Up);
        }
        _ => {}
    }
}

/// A session summary from a result's `session` member, when it has one.
pub(crate) fn session_of(v: &Value) -> Option<SessionSummary> {
    v.get("session")
        .cloned()
        .and_then(|s| serde_json::from_value(s).ok())
}

/// Whether the machine is connected (a call may go to it).
pub(crate) fn connected(handle: &Handle) -> bool {
    let st = handle.lock();
    st.machine.status == MachineStatus::Connected
        && st.link.as_ref().is_some_and(|l| !l.is_closed())
}
