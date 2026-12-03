//! Requests the agent waits on a person for: `session/request_permission`
//! becomes a permission request, `elicitation/create` (form mode) a question
//! request.
//!
//! Permission options keep their ACP ids and kinds (`allow_once`,
//! `allow_always`, `reject_once` as `deny`, `reject_always` as
//! `deny_always`). A `declined` resolution picks the agent's `reject_once`
//! option (or `reject_always`, or answers `cancelled` when it offers
//! neither).
//!
//! Elicitation: answers accept the form with its content; a `declined`
//! resolution answers `decline`; a request withdrawn because the turn was
//! interrupted or ended answers `cancel`. URL-mode elicitation is not
//! advertised and is declined.

use std::sync::Arc;

use ac_protocol::driver::{DriverError, DriverRequest};
use ac_protocol::error::ErrorObject;
use ac_protocol::jsonrpc::RpcId;
use ac_protocol::model::{
    Liveness, PermissionOption, PermissionPrompt, PermissionRequest, QuestionPrompt,
    QuestionRequest, RequestBody, Resolution,
};
use agent_client_protocol::v1::schema as acp;
use serde_json::{Value, json};

use crate::convert::permission_kind;
use crate::elicit::Form;
use crate::state::{Inner, PendingKind, PendingRequest};
use crate::tools;

fn cancelled_permission() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

fn selected_permission(option_id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option_id}})
}

/// The answer that tells the agent a request is no longer awaited.
fn cancel_answer(kind: &PendingKind) -> Value {
    match kind {
        PendingKind::Permission { .. } => cancelled_permission(),
        PendingKind::Question(_) => json!({"action": "cancel"}),
    }
}

async fn open(inner: &Inner, rpc_id: RpcId, kind: PendingKind, request: DriverRequest) {
    let id = request.id.clone();
    let answer = cancel_answer(&kind);
    {
        inner.st().requests.insert(
            id.clone(),
            PendingRequest {
                rpc_id: rpc_id.clone(),
                kind,
            },
        );
    }
    if let Err(e) = inner.emitter.request_opened(request).await {
        tracing::debug!("request not opened: {e}");
        inner.st().requests.remove(&id);
        inner.conn.respond(rpc_id, Ok(answer));
    }
}

/// `session/request_permission`.
pub(crate) async fn permission(
    inner: &Arc<Inner>,
    rpc_id: RpcId,
    params: Option<Value>,
    ready: bool,
) {
    let req: acp::RequestPermissionRequest =
        match serde_json::from_value(params.unwrap_or(Value::Null)) {
            Ok(r) => r,
            Err(e) => {
                inner
                    .conn
                    .respond(rpc_id, Err(ErrorObject::invalid_params(e.to_string())));
                return;
            }
        };
    if !ready || req.options.is_empty() {
        inner.conn.respond(rpc_id, Ok(cancelled_permission()));
        return;
    }
    let item_id = tools::ensure_for_request(inner, &req.tool_call).await;
    let title = req
        .tool_call
        .fields
        .title
        .clone()
        .or_else(|| {
            let st = inner.st();
            st.tools
                .get(&req.tool_call.tool_call_id.to_string())
                .map(|t| t.title.clone())
                .filter(|t| !t.is_empty())
        })
        .unwrap_or_else(|| "Allow the agent to use a tool?".to_owned());
    let options: Vec<PermissionOption> = req
        .options
        .iter()
        .map(|o| PermissionOption {
            id: o.option_id.to_string(),
            label: o.name.clone(),
            kind: permission_kind(&o.kind),
        })
        .collect();
    let find = |k: acp::PermissionOptionKind| {
        req.options
            .iter()
            .find(|o| o.kind == k)
            .map(|o| o.option_id.to_string())
    };
    let reject = find(acp::PermissionOptionKind::RejectOnce)
        .or_else(|| find(acp::PermissionOptionKind::RejectAlways));
    let kind = PendingKind::Permission {
        option_ids: options.iter().map(|o| o.id.clone()).collect(),
        reject,
    };
    let request = DriverRequest {
        id: inner.emitter.next_id("perm"),
        item_id,
        liveness: Liveness::Live,
        body: RequestBody::Permission(PermissionRequest {
            permission: PermissionPrompt {
                title,
                description: None,
                options,
            },
        }),
    };
    open(inner, rpc_id, kind, request).await;
}

/// `elicitation/create`.
pub(crate) async fn elicitation(
    inner: &Arc<Inner>,
    rpc_id: RpcId,
    params: Option<Value>,
    ready: bool,
) {
    let req: acp::CreateElicitationRequest =
        match serde_json::from_value(params.unwrap_or(Value::Null)) {
            Ok(r) => r,
            Err(e) => {
                inner
                    .conn
                    .respond(rpc_id, Err(ErrorObject::invalid_params(e.to_string())));
                return;
            }
        };
    let acp::ElicitationMode::Form(form) = &req.mode else {
        inner.conn.respond(rpc_id, Ok(json!({"action": "decline"})));
        return;
    };
    if !ready {
        inner.conn.respond(rpc_id, Ok(json!({"action": "cancel"})));
        return;
    }
    let item_id = match &form.scope {
        acp::ElicitationScope::Session(s) => s.tool_call_id.as_ref().and_then(|t| {
            let st = inner.st();
            st.tools
                .get(&t.to_string())
                .filter(|t| t.open)
                .map(|t| t.item_id.clone())
        }),
        _ => None,
    };
    let (form, questions) = Form::from_schema(&form.requested_schema, &req.message);
    let request = DriverRequest {
        id: inner.emitter.next_id("question"),
        item_id,
        liveness: Liveness::Live,
        body: RequestBody::Question(QuestionRequest {
            question: QuestionPrompt { questions },
        }),
    };
    open(inner, rpc_id, PendingKind::Question(form), request).await;
}

/// The agent's answer for a resolution, or why it does not fit.
fn answer(kind: &PendingKind, resolution: &Resolution) -> Result<Value, DriverError> {
    let bad = |message: String| DriverError::InvalidParams { message };
    match (kind, resolution) {
        (PendingKind::Permission { option_ids, .. }, Resolution::Option(o)) => {
            if option_ids.contains(&o.option_id) {
                Ok(selected_permission(&o.option_id))
            } else {
                Err(bad(format!(
                    "`{}` is not an option of this request",
                    o.option_id
                )))
            }
        }
        (PendingKind::Permission { .. }, Resolution::Answers(_)) => {
            Err(bad("a permission request is answered with an option".into()))
        }
        (PendingKind::Permission { reject, .. }, _) => Ok(match reject {
            Some(id) => selected_permission(id),
            None => cancelled_permission(),
        }),
        (PendingKind::Question(form), Resolution::Answers(a)) => {
            let content = form.answer(&a.answers).map_err(bad)?;
            Ok(json!({"action": "accept", "content": content}))
        }
        (PendingKind::Question(_), Resolution::Option(_)) => {
            Err(bad("a question request is answered with answers".into()))
        }
        (PendingKind::Question(_), _) => Ok(json!({"action": "decline"})),
    }
}

/// Answers an open request.
pub(crate) async fn resolve(
    inner: &Inner,
    id: &str,
    resolution: Resolution,
) -> Result<(), DriverError> {
    let (rpc_id, value) = {
        let mut st = inner.st();
        let Some(pending) = st.requests.get(id) else {
            return Err(DriverError::NotFound {
                message: format!("request `{id}` is not open"),
            });
        };
        let value = answer(&pending.kind, &resolution)?;
        let rpc_id = pending.rpc_id.clone();
        st.requests.remove(id);
        (rpc_id, value)
    };
    inner.emitter.request_resolved(id).await;
    inner.conn.respond(rpc_id, Ok(value));
    Ok(())
}

/// Stops waiting on every open request: answers the agent with the
/// cancelled outcome and withdraws them. With `send` false only the agent
/// is answered (the emitter withdraws them when the turn completes).
pub(crate) async fn cancel_all(inner: &Inner, send: bool) {
    let pending: Vec<(String, PendingRequest)> = inner.st().requests.drain().collect();
    for (id, p) in pending {
        inner.conn.respond(p.rpc_id, Ok(cancel_answer(&p.kind)));
        if send && let Err(e) = inner.emitter.request_withdrawn(&id).await {
            tracing::debug!("could not withdraw `{id}`: {e}");
        }
    }
}
