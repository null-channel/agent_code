//! The pump: one task per session that turns what the app-server sends
//! (notifications, server requests, the end of its output) into events, in
//! order.

use std::sync::Arc;

use ac_driver_api::EmitError;
use ac_protocol::driver::{DriverItem, DriverRequest};
use ac_protocol::model::{
    DeltaChannel, ItemBody, ItemPatch, ItemStatus, Liveness, NoticeCode, NoticeItem, NoticeLevel,
    PlanEntry, PlanEntryStatus, PlanItem, StopReason, ToolContent,
};
use serde_json::Value;
use tokio::sync::mpsc;

use super::state::{OpenRequest, Shared, State};
use crate::items::{file_change, map_item};
use crate::ratelimit;
use crate::requests;
use crate::rpc::Inbound;
use crate::wire::items::ThreadItem;
use crate::wire::notify::{DeltaKind, ItemEvent, Notification, PlanStep};
use crate::wire::server::ServerRequest;
use crate::wire::{METHOD_NOT_FOUND, RequestId, RpcErrorObject};

type R = Result<(), EmitError>;

/// Runs until the app-server's output ends, the session closes or the
/// server drops the event channel.
pub async fn run(shared: Arc<Shared>, mut inbound: mpsc::UnboundedReceiver<Inbound>) {
    while let Some(msg) = inbound.recv().await {
        // The title thread's messages never reach the session.
        let Some(msg) = crate::title::route(&shared, msg) else {
            continue;
        };
        let mut st = shared.state.lock().await;
        if st.closed || st.dead {
            break;
        }
        let r = match msg {
            Inbound::Notification { method, params } => {
                notification(&shared, &mut st, Notification::parse(&method, params)).await
            }
            Inbound::Request { id, method, params } => {
                server_request(&shared, &mut st, id, &method, params).await
            }
            Inbound::Closed(reason) => {
                let message = format!("the Codex app-server exited: {reason}");
                shared.fatal(&mut st, message).await;
                break;
            }
        };
        match r {
            Ok(()) => {}
            Err(EmitError::Closed) => {
                // `fatal` was sent or the server dropped the channel: the
                // session is over either way.
                st.dead = true;
                shared.kill();
                break;
            }
            Err(EmitError::Invalid(m)) => tracing::warn!("codex driver dropped an event: {m}"),
        }
    }
}

/// True when a turn-scoped message is for the running turn of our thread.
fn current(shared: &Shared, st: &State, thread_id: &str, turn_id: &str) -> bool {
    (thread_id.is_empty() || thread_id == shared.thread_id) && st.turn.as_deref() == Some(turn_id)
}

async fn notification(shared: &Shared, st: &mut State, n: Notification) -> R {
    let em = &shared.emitter;
    match n {
        Notification::ItemStarted(e) => item_started(shared, st, e).await,
        Notification::ItemCompleted(e) => item_completed(shared, st, e).await,
        Notification::Delta(d) => {
            if !current(shared, st, &d.at.thread_id, &d.at.turn_id) {
                return Ok(());
            }
            let Some(id) = st.items.get(&d.at.item_id).cloned() else {
                return Ok(());
            };
            let channel = match d.kind {
                DeltaKind::Text | DeltaKind::ReasoningSummary => DeltaChannel::Text,
                DeltaKind::Output => DeltaChannel::Output,
            };
            em.item_delta(&id, channel, &d.delta).await
        }
        Notification::ReasoningPartAdded(at) => {
            if !current(shared, st, &at.thread_id, &at.turn_id) {
                return Ok(());
            }
            let Some(id) = st.items.get(&at.item_id).cloned() else {
                return Ok(());
            };
            match em.item(&id).await.map(|i| i.body) {
                Some(ItemBody::Reasoning(r)) if !r.text.is_empty() => {
                    em.item_delta(&id, DeltaChannel::Text, "\n\n").await
                }
                _ => Ok(()),
            }
        }
        Notification::PatchUpdated { at, changes } => {
            if !current(shared, st, &at.thread_id, &at.turn_id) {
                return Ok(());
            }
            let Some(id) = st.items.get(&at.item_id).cloned() else {
                return Ok(());
            };
            let patch = ItemPatch {
                status: None,
                body: Some(file_change(&changes)),
            };
            em.item_updated(&id, patch).await
        }
        Notification::McpProgress { at, message } => {
            if !current(shared, st, &at.thread_id, &at.turn_id) {
                return Ok(());
            }
            let Some(id) = st.items.get(&at.item_id).cloned() else {
                return Ok(());
            };
            let Some(ItemBody::ToolCall(mut t)) = em.item(&id).await.map(|i| i.body) else {
                return Ok(());
            };
            t.content = vec![ToolContent::text(message)];
            let patch = ItemPatch {
                status: None,
                body: Some(ItemBody::ToolCall(t)),
            };
            em.item_updated(&id, patch).await
        }
        Notification::PlanUpdated {
            thread_id,
            turn_id,
            plan,
        } => {
            if !current(shared, st, &thread_id, &turn_id) {
                return Ok(());
            }
            plan_updated(shared, st, &turn_id, &plan).await
        }
        Notification::TokenUsage(u) => {
            if !u.thread_id.is_empty() && u.thread_id != shared.thread_id {
                return Ok(());
            }
            let in_turn = st.turn.as_deref() == Some(u.turn_id.as_str());
            match st.usage.update(&u.token_usage, in_turn) {
                Some(usage) => em.usage(usage).await,
                None => Ok(()),
            }
        }
        Notification::RateLimits(snapshot) => {
            for info in ratelimit::infos(&snapshot) {
                em.rate_limit(info).await?;
            }
            Ok(())
        }
        Notification::AccountUpdated { auth_mode } => {
            st.billing = crate::probe::billing_for_auth_mode(auth_mode.as_deref());
            st.usage.set_billing(st.billing.clone());
            Ok(())
        }
        Notification::Error {
            thread_id,
            turn_id,
            error,
            will_retry,
        } => {
            if !current(shared, st, &thread_id, &turn_id) {
                return Ok(());
            }
            if will_retry {
                notice(
                    shared,
                    st,
                    NoticeLevel::Warning,
                    NoticeCode::Retry,
                    &error.message,
                )
                .await
            } else {
                st.turn_error = Some(error.message);
                Ok(())
            }
        }
        Notification::ModelRerouted {
            thread_id,
            turn_id,
            from,
            to,
        } => {
            if !current(shared, st, &thread_id, &turn_id) {
                return Ok(());
            }
            let text = format!("Codex served {to} instead of {from}.");
            notice(
                shared,
                st,
                NoticeLevel::Info,
                NoticeCode::ModelRerouted,
                &text,
            )
            .await
        }
        Notification::RequestResolved {
            thread_id,
            request_id,
        } => {
            if !thread_id.is_empty() && thread_id != shared.thread_id {
                return Ok(());
            }
            let Some(id) = st.by_codex.remove(&request_id) else {
                return Ok(());
            };
            st.requests.remove(&id);
            if em.is_request_open(&id).await {
                em.request_withdrawn(&id).await
            } else {
                Ok(())
            }
        }
        Notification::TurnCompleted { thread_id, turn } => {
            if !current(shared, st, &thread_id, &turn.id) {
                return Ok(());
            }
            if let Some(plan) = st.plan_item.clone() {
                em.complete_item(&plan, ItemStatus::Completed).await?;
            }
            let (stop, error) = match turn.status.as_str() {
                "completed" => (StopReason::EndTurn, None),
                "interrupted" => (StopReason::Interrupted, None),
                "failed" => {
                    let msg = turn
                        .error
                        .map(|e| e.message)
                        .filter(|m| !m.is_empty())
                        .or_else(|| st.turn_error.take());
                    (StopReason::Error, msg)
                }
                _ => (StopReason::Other, None),
            };
            super::subagents::end_turn(shared, st).await?;
            let usage = st.usage.turn_completed();
            let r = em.turn_completed(stop, usage, error).await;
            // The emitter withdrew the turn's requests. A request opened
            // outside the turn (an MCP elicitation Codex could not tie to a
            // turn) stays open and answerable.
            let ids: Vec<String> = st.requests.keys().cloned().collect();
            for id in ids {
                if !em.is_request_open(&id).await
                    && let Some(open) = st.requests.remove(&id)
                {
                    st.by_codex.remove(&open.codex_id);
                }
            }
            st.end_turn();
            r
        }
        Notification::ThreadNameUpdated { thread_id, name } => {
            crate::title::codex_named(shared, st, &thread_id, name).await
        }
        Notification::TurnStarted { .. } | Notification::Other(_) => Ok(()),
    }
}

async fn item_started(shared: &Shared, st: &mut State, e: ItemEvent) -> R {
    if !current(shared, st, &e.thread_id, &e.turn_id) || st.items.contains_key(e.item.id()) {
        return Ok(());
    }
    // Activity markers can arrive while a coordination call is still pending.
    if matches!(&e.item, ThreadItem::Activity(a) if a.kind == "started") {
        st.item_id(e.item.id());
        return super::subagents::observe(shared, st, &e.item).await;
    }
    let Some((body, status)) = map_item(&e.item, None) else {
        return Ok(());
    };
    let status = if status.is_final() {
        ItemStatus::InProgress
    } else {
        status
    };
    let id = st.item_id(e.item.id());
    shared
        .emitter
        .item_started(DriverItem {
            id: id.clone(),
            parent_id: None,
            status,
            body,
        })
        .await?;
    super::async_questions::open(shared, st, &id, &e.item).await
}

async fn item_completed(shared: &Shared, st: &mut State, e: ItemEvent) -> R {
    if !current(shared, st, &e.thread_id, &e.turn_id) {
        return Ok(());
    }
    if matches!(&e.item, ThreadItem::Activity(a) if a.kind == "started" && st.items.contains_key(&a.id))
    {
        return Ok(());
    }
    super::subagents::observe(shared, st, &e.item).await?;
    let id = match st.items.get(e.item.id()) {
        Some(id) => id.clone(),
        None => st.item_id(e.item.id()),
    };
    let prev = shared.emitter.item(&id).await.map(|i| i.body);
    let Some((body, status)) = map_item(&e.item, prev.as_ref()) else {
        return Ok(());
    };
    let status = if status.is_final() {
        status
    } else {
        ItemStatus::Completed
    };
    shared
        .emitter
        .item_completed(DriverItem {
            id: id.clone(),
            parent_id: None,
            status,
            body,
        })
        .await?;
    super::async_questions::open(shared, st, &id, &e.item).await
}

fn plan_status(s: &str) -> PlanEntryStatus {
    match s {
        "completed" => PlanEntryStatus::Completed,
        "inProgress" | "in_progress" => PlanEntryStatus::InProgress,
        _ => PlanEntryStatus::Pending,
    }
}

async fn plan_updated(shared: &Shared, st: &mut State, turn_id: &str, plan: &[PlanStep]) -> R {
    let body = ItemBody::Plan(PlanItem {
        entries: plan
            .iter()
            .map(|p| PlanEntry {
                text: p.step.clone(),
                status: plan_status(&p.status),
            })
            .collect(),
    });
    match st.plan_item.clone() {
        Some(id) => {
            let patch = ItemPatch {
                status: None,
                body: Some(body),
            };
            shared.emitter.item_updated(&id, patch).await
        }
        None => {
            let id = st.item_id(&format!("plan-{turn_id}"));
            st.plan_item = Some(id.clone());
            shared
                .emitter
                .item_started(DriverItem {
                    id,
                    parent_id: None,
                    status: ItemStatus::InProgress,
                    body,
                })
                .await
        }
    }
}

async fn notice(
    shared: &Shared,
    st: &mut State,
    level: NoticeLevel,
    code: NoticeCode,
    text: &str,
) -> R {
    let id = shared.emitter.next_id("codex-notice");
    st.used_items.insert(id.clone());
    shared
        .emitter
        .item_completed(DriverItem {
            id,
            parent_id: None,
            status: ItemStatus::Completed,
            body: ItemBody::Notice(NoticeItem {
                level,
                code,
                text: text.to_owned(),
            }),
        })
        .await
}

async fn server_request(
    shared: &Shared,
    st: &mut State,
    codex_id: RequestId,
    method: &str,
    params: Value,
) -> R {
    let req = ServerRequest::parse(method, params);
    let ours = req.thread_id().is_empty() || req.thread_id() == shared.thread_id;
    let item_id = match &req {
        ServerRequest::CommandApproval(p) => st.items.get(&p.item_id).cloned(),
        ServerRequest::FileChangeApproval(p) => st.items.get(&p.item_id).cloned(),
        ServerRequest::PermissionsApproval(p) => st.items.get(&p.item_id).cloned(),
        ServerRequest::UserInput(p) => st.items.get(&p.item_id).cloned(),
        _ => None,
    };
    let file_title = match &item_id {
        Some(id) => match shared.emitter.item(id).await.map(|i| i.body) {
            Some(ItemBody::ToolCall(t)) => t.tool.title,
            _ => None,
        },
        None => None,
    };
    let opened = if ours {
        requests::open(&req, file_title)
    } else {
        None
    };
    let Some((body, answerer)) = opened else {
        let err = RpcErrorObject {
            code: METHOD_NOT_FOUND,
            message: format!("`{method}` is not supported by this client"),
            data: None,
        };
        shared.rpc.respond(&codex_id, Err(&err));
        return Ok(());
    };
    let mut id = format!("codex-{codex_id}");
    if !st.used_requests.insert(id.clone()) {
        id = shared.emitter.next_id(&id);
    }
    let request = DriverRequest {
        id: id.clone(),
        item_id,
        liveness: Liveness::Live,
        body,
    };
    match shared.emitter.request_opened(request).await {
        Ok(()) => {}
        Err(EmitError::Invalid(m)) => {
            // Never leave Codex waiting on an answer nobody can give.
            tracing::warn!("codex driver declined a request it could not open: {m}");
            shared
                .rpc
                .respond(&codex_id, Ok(&requests::decline(&answerer)));
            return Ok(());
        }
        Err(e) => return Err(e),
    }
    st.by_codex.insert(codex_id.clone(), id.clone());
    st.requests.insert(id, OpenRequest { codex_id, answerer });
    Ok(())
}
