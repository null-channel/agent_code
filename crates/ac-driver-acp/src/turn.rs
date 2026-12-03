//! Turns: start, end, cancel, and closing the session.

use std::sync::Arc;
use std::time::Duration;

use ac_protocol::driver::DriverError;
use ac_protocol::error::ErrorObject;
use ac_protocol::model::{ContentBlock, ItemStatus, StopReason, TokenUsage};
use agent_client_protocol::v1::schema as acp;
use serde_json::Value;

use crate::convert;
use crate::requests;
use crate::state::{Inner, Phase, TurnState};
use crate::usage::meta_tokens;

/// Starts a turn: sends `turn_started`, then `session/prompt`.
pub(crate) async fn start(inner: &Arc<Inner>, input: Vec<ContentBlock>) -> Result<(), DriverError> {
    if *inner.lifecycle.lock().await != Phase::Ready || inner.emitter.is_dead().await {
        return Err(inner.crashed("the agent is no longer running").await);
    }
    let (turn_id, request) = {
        let mut st = inner.st();
        if st.turn.is_some() {
            return Err(DriverError::InvalidState {
                message: "a turn is already running".into(),
            });
        }
        let prompt = convert::prompt(&input, &inner.cwd, st.caps.images)?;
        let session_id = st.session_id.clone().unwrap_or_default();
        let turn_id = inner.emitter.next_id("turn");
        st.turn = Some(TurnState {
            id: turn_id.clone(),
            cancel_requested: false,
        });
        // The emitter cancels items left open from outside a turn.
        st.message = None;
        st.thought = None;
        st.plan_item = None;
        st.usage.turn_started();
        (turn_id, acp::PromptRequest::new(session_id, prompt))
    };
    if let Err(e) = inner.emitter.turn_started(&turn_id).await {
        inner.st().turn = None;
        return Err(DriverError::InvalidState {
            message: format!("the turn could not start: {e}"),
        });
    }
    if let Err(e) = inner.conn.request_prompt(&request, &turn_id) {
        // The agent is gone; the pump sends `fatal`.
        tracing::debug!("session/prompt not sent: {e}");
    }
    Ok(())
}

/// The `session/prompt` response for `turn_id` arrived.
pub(crate) async fn prompt_done(inner: &Inner, turn_id: &str, outcome: Result<Value, ErrorObject>) {
    let cancelled = inner
        .st()
        .turn
        .as_ref()
        .is_some_and(|t| t.id == turn_id && t.cancel_requested);
    match outcome {
        Ok(v) => {
            let meta = v.get("_meta").and_then(Value::as_object);
            let tokens = meta_tokens(meta);
            if tokens.is_some() {
                crate::updates::declare_per_turn_usage(inner).await;
            }
            let stop = match serde_json::from_value::<acp::PromptResponse>(v.clone()) {
                Ok(r) => convert::stop_reason(&r.stop_reason),
                Err(e) => {
                    tracing::debug!("unreadable session/prompt result: {e}");
                    StopReason::Other
                }
            };
            let stop = if cancelled && stop == StopReason::EndTurn {
                StopReason::Interrupted
            } else {
                stop
            };
            finish(inner, turn_id, stop, None, tokens).await;
        }
        Err(_) if cancelled => finish(inner, turn_id, StopReason::Interrupted, None, None).await,
        Err(e) => finish(inner, turn_id, StopReason::Error, Some(e.message), None).await,
    }
}

/// Ends the turn `turn_id` if it is still running: completes the streamed
/// items, answers requests still open, then sends `turn_completed`.
pub(crate) async fn finish(
    inner: &Inner,
    turn_id: &str,
    stop: StopReason,
    error: Option<String>,
    tokens: Option<TokenUsage>,
) {
    let _order = inner.tool_emit.lock().await;
    let (complete, usage) = {
        let mut st = inner.st();
        if st.turn.as_ref().is_none_or(|t| t.id != turn_id) {
            return;
        }
        st.turn = None;
        if let Some(t) = tokens {
            st.usage.set_tokens(t);
        }
        let caps = st.caps.clone();
        let usage = st.usage.current(&caps);
        st.usage.turn_ended();
        let mut complete: Vec<String> = [st.message.take(), st.thought.take()]
            .into_iter()
            .flatten()
            .map(|t| t.item_id)
            .collect();
        complete.extend(st.plan_item.take());
        let normal = stop != StopReason::Interrupted;
        for ts in st.tools.values_mut().filter(|t| t.open) {
            ts.open = false;
            // Interrupted calls are completed as cancelled by the emitter.
            if normal {
                complete.push(ts.item_id.clone());
            }
        }
        (complete, usage)
    };
    requests::cancel_all(inner, false).await;
    for id in complete {
        let _ = inner
            .emitter
            .complete_item(&id, ItemStatus::Completed)
            .await;
    }
    if let Err(e) = inner.emitter.turn_completed(stop, usage, error).await {
        tracing::debug!("turn_completed not sent: {e}");
    }
}

/// Asks the agent to stop the running turn: `session/cancel`, withdraws
/// open requests (answering the agent `cancelled`), and ends the turn
/// itself if the agent has not within the grace period.
pub(crate) async fn interrupt(inner: &Arc<Inner>) -> Result<(), DriverError> {
    let (turn_id, session_id) = {
        let mut st = inner.st();
        let session_id = st.session_id.clone().unwrap_or_default();
        let Some(turn) = st.turn.as_mut() else {
            return Ok(());
        };
        if turn.cancel_requested {
            return Ok(());
        }
        turn.cancel_requested = true;
        (turn.id.clone(), session_id)
    };
    if let Err(e) = inner
        .conn
        .notify("session/cancel", &acp::CancelNotification::new(session_id))
    {
        tracing::debug!("session/cancel not sent: {e}");
    }
    requests::cancel_all(inner, true).await;
    let grace = inner.settings.cancel_grace;
    let timer_inner = inner.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        finish(&timer_inner, &turn_id, StopReason::Interrupted, None, None).await;
    });
    inner.add_task(task);
    Ok(())
}

/// Closes the session: ends a running turn, releases terminals, closes the
/// ACP session when the agent supports it, and stops the agent.
pub(crate) async fn close(inner: &Arc<Inner>) -> Result<(), DriverError> {
    {
        let mut phase = inner.lifecycle.lock().await;
        if *phase == Phase::Dead {
            inner.emitter.close().await;
            inner.shutdown();
            return Ok(());
        }
        *phase = Phase::Closed;
    }
    let running = inner.st().turn.as_ref().map(|t| t.id.clone());
    if let Some(turn_id) = running {
        interrupt(inner).await?;
        let deadline =
            tokio::time::Instant::now() + inner.settings.cancel_grace.min(Duration::from_secs(2));
        while inner.st().turn.is_some() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        finish(inner, &turn_id, StopReason::Interrupted, None, None).await;
    }
    crate::host::release_all(inner).await;
    let (can_close, session_id) = {
        let st = inner.st();
        (st.can_close, st.session_id.clone())
    };
    if can_close && let Some(sid) = session_id {
        let req = acp::CloseSessionRequest::new(sid);
        let _ = inner
            .conn
            .request("session/close", &req, Some(Duration::from_secs(2)))
            .await;
    }
    inner.emitter.close().await;
    inner.shutdown();
    Ok(())
}
