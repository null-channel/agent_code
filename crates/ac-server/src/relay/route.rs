//! Which calls go to a machine, and passing them on.
//!
//! A call goes to a machine when, in this order: its params have a
//! `machine_id` (removed before it is passed on); its `session_id` is a
//! relayed session; its `project_id` is a relayed project. It runs after
//! the connection's scope check and before the local handlers and the local
//! idempotency record: the params go on as they came, `idempotency_key`
//! included, and the machine keeps the record. Never passed on:
//! `initialize`, `ping`, `server/*`, `auth/*`, `telemetry/*`, `usage/*`,
//! `machine/*`.
//!
//! The machine sees this server as the caller, with this server's scopes,
//! not the client's. What the method table asks is checked before routing;
//! what a handler asks beyond it is asked here ([`beyond_the_table`]).
//!
//! A session id this server has not seen is looked for in the local store,
//! then asked of the connected machines (`session/get`), before the local
//! handler answers `not_found`.

use std::sync::Arc;

use ac_protocol::methods::{SessionListParams, SessionUnsubscribeResult, names};
use ac_protocol::model::Scope;
use ac_protocol::{ErrorObject, ProjectId, RpcId, RpcResponse, SessionId};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::link::{Asker, Pending, fail};
use super::machine::Handle;
use super::reader::{connected, session_of, unsubscribe};
use super::sessions::held_page;
use crate::conn::ConnState;
use crate::conn::outbound::Outbound;
use crate::dispatch::{Reply, ok};
use crate::server::Shared;

/// Methods answered here whatever their params say.
fn never_passed_on(method: &str) -> bool {
    method == names::INITIALIZE
        || method == names::PING
        || ["server/", "auth/", "telemetry/", "usage/", "machine/"]
            .iter()
            .any(|p| method.starts_with(p))
}

fn id_param<T: serde::de::DeserializeOwned>(params: &Value, key: &str) -> Option<T> {
    params
        .get(key)
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
}

/// Routes a call. `None`: this server handles it.
pub(crate) async fn route(
    shared: &Arc<Shared>,
    conn: &ConnState,
    out: &Arc<Outbound>,
    id: &RpcId,
    method: &str,
    params: &Value,
) -> Option<Result<Reply, ErrorObject>> {
    if never_passed_on(method) || !shared.relay.is_active() {
        return None;
    }
    let mut params = params.clone();
    let handle = match params.as_object_mut().and_then(|m| m.remove("machine_id")) {
        Some(Value::String(mid)) => match shared.relay.get(&mid) {
            Some(h) => h,
            None => return Some(Err(ErrorObject::not_found(mid))),
        },
        _ => {
            if let Some(sid) = id_param::<SessionId>(&params, "session_id") {
                find_session(shared, &sid).await?
            } else {
                let pid = id_param::<ProjectId>(&params, "project_id")?;
                shared.relay.machine_of_project(&pid)?
            }
        }
    };
    if method == names::SESSION_UNSUBSCRIBE {
        return Some(leave(&handle, conn, &params));
    }
    if let Some(scope) = beyond_the_table(method, &params, conn) {
        return Some(Err(ErrorObject::forbidden(scope)));
    }
    if !connected(&handle) {
        if method == names::SESSION_LIST
            && let Ok(q) = serde_json::from_value::<SessionListParams>(params.clone())
        {
            return Some(ok(held_page(&handle, &q)));
        }
        return Some(Err(ErrorObject::unavailable(handle.id.as_str())));
    }
    let sid = (method == names::SESSION_SUBSCRIBE)
        .then(|| id_param::<SessionId>(&params, "session_id"))
        .flatten();
    Some(pass_on(&handle, conn, out, id, method, params, sid).await)
}

/// A scope a handler asks of the caller beyond the method table's.
///
/// `agent/probe` with a project may start a program the project's files
/// name, which needs `operate` (`dispatch::info::agent_probe`). Whether the
/// agent is the project's own is only known on the machine, so here every
/// probe that names a project needs it; one that names only the machine
/// reaches the machine's own agents and passes with `read`.
fn beyond_the_table(method: &str, params: &Value, conn: &ConnState) -> Option<Scope> {
    let probes_a_project =
        method == names::AGENT_PROBE && params.get("project_id").is_some_and(|v| !v.is_null());
    (probes_a_project && !conn.scopes.contains(&Scope::Operate)).then_some(Scope::Operate)
}

/// Passes a call on and waits until its answer is queued on the asking
/// connection (by the reader, in order with the machine's events).
async fn pass_on(
    handle: &Handle,
    conn: &ConnState,
    out: &Arc<Outbound>,
    id: &RpcId,
    method: &str,
    params: Value,
    subscribe: Option<SessionId>,
) -> Result<Reply, ErrorObject> {
    let Some(link) = handle.link() else {
        return Err(ErrorObject::unavailable(handle.id.as_str()));
    };
    let (done, settled) = oneshot::channel();
    let asker = Asker {
        conn: conn.id,
        out: out.clone(),
        id: id.clone(),
        done,
    };
    let waiter = match subscribe {
        Some(sid) => {
            *handle.lock().subscribing.entry(sid.clone()).or_insert(0) += 1;
            Pending::Subscribe(sid, asker)
        }
        None => Pending::Forward(asker),
    };
    if let Err(w) = link.send(method, params, waiter) {
        if let Pending::Subscribe(sid, _) = &w {
            let mut st = handle.lock();
            st.subscribing.remove(sid);
        }
        fail(w, link.unavailable());
        return Ok(Reply::Sent);
    }
    if settled.await.is_err() {
        // Dropped unsettled (the machine was removed meanwhile): nothing was
        // queued for this call.
        out.push_response(RpcResponse::error(Some(id.clone()), link.unavailable()));
    }
    Ok(Reply::Sent)
}

/// `session/unsubscribe` of a relayed session: this connection stops
/// receiving its events; the last receiver to go unsubscribes from the
/// machine.
fn leave(handle: &Handle, conn: &ConnState, params: &Value) -> Result<Reply, ErrorObject> {
    let Some(sid) = id_param::<SessionId>(params, "session_id") else {
        return Err(ErrorObject::invalid_param("session_id", "missing"));
    };
    let idle = {
        let mut st = handle.lock();
        let emptied = match st.receivers.get_mut(&sid) {
            Some(list) => {
                list.retain(|r| r.conn != conn.id);
                list.is_empty()
            }
            None => false,
        };
        if emptied {
            st.receivers.remove(&sid);
        }
        emptied && !st.subscribing.contains_key(&sid)
    };
    if idle && let Some(link) = handle.link() {
        unsubscribe(&link, &sid);
    }
    ok(SessionUnsubscribeResult {})
}

/// The machine a session is on: by what was listed, else, when it is not
/// this server's, by asking the connected machines.
async fn find_session(shared: &Arc<Shared>, sid: &SessionId) -> Option<Arc<Handle>> {
    if let Some(h) = shared.relay.machine_of_session(sid) {
        return Some(h);
    }
    let id = sid.clone();
    let local = shared
        .db
        .rpc(move |s| async move { s.session(id).await })
        .await;
    if !matches!(local, Ok(None)) {
        return None;
    }
    for h in shared.relay.handles() {
        let Some(link) = h.link().filter(|_| connected(&h)) else {
            continue;
        };
        let Ok(v) = link
            .call(names::SESSION_GET, json!({ "session_id": sid }))
            .await
        else {
            continue;
        };
        let Some(s) = session_of(&v) else { continue };
        let mut st = h.lock();
        if st.hidden.contains(&s.project_id) {
            continue;
        }
        st.sessions.insert(s.id.clone(), s);
        drop(st);
        return Some(h);
    }
    None
}
