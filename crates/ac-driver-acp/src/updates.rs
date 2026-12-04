//! `session/update` notifications: messages, thoughts, tool calls, plans,
//! commands, modes, config options, usage and the session's title.
//!
//! Each update is parsed with the ACP v1 types. An update this version does
//! not know, or one that does not parse, is skipped with a debug log, never
//! fatal. Tool call content blocks that do not parse are dropped from the
//! update first, so one unknown block does not lose the whole update.
//!
//! Before `ready` (while the session is being set up or loaded) only state is
//! recorded: commands, config and usage. Items replayed by `session/load`
//! are dropped: the server already has the history.
//!
//! Capabilities ACP does not advertise up front are declared when first
//! seen: the first thought chunk declares `reasoning: full`, the first plan
//! declares `plan`, the first per-turn token counts declare
//! `usage: per_turn`. Each is announced with `config_changed` before the
//! event that needs it.

use std::sync::Arc;

use ac_protocol::driver::DriverItem;
use ac_protocol::model::{
    AgentMessageItem, Capabilities, DeltaChannel, ItemBody, ItemPatch, ItemStatus, PlanItem,
    Reasoning, ReasoningItem, SlashCommand, UsageDetail,
};
use agent_client_protocol::v1::schema as acp;
use serde_json::Value;

use crate::convert;
use crate::state::{Inner, TextItem};
use crate::tools;
use crate::usage::meta_tokens;

/// Drops tool call content blocks that do not parse.
fn sanitize(update: &mut Value) {
    let kind = update.get("sessionUpdate").and_then(Value::as_str);
    if !matches!(kind, Some("tool_call" | "tool_call_update")) {
        return;
    }
    if let Some(Value::Array(items)) = update.get_mut("content") {
        items.retain(|c| serde_json::from_value::<acp::ToolCallContent>(c.clone()).is_ok());
    }
}

/// Handles one `session/update`. `ready` is false while the session is
/// being opened.
pub(crate) async fn handle(inner: &Arc<Inner>, params: Option<Value>, ready: bool) {
    let Some(Value::Object(mut params)) = params else {
        return;
    };
    if let (Some(Value::String(sid)), Some(ours)) =
        (params.get("sessionId"), inner.st().session_id.clone())
        && *sid != ours
    {
        tracing::debug!("ignoring an update for another session `{sid}`");
        return;
    }
    let Some(mut update) = params.remove("update") else {
        return;
    };
    sanitize(&mut update);
    let kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let update: acp::SessionUpdate = match serde_json::from_value(update) {
        Ok(u) => u,
        Err(e) => {
            tracing::debug!("ignoring session update `{kind}`: {e}");
            return;
        }
    };
    if !ready {
        record(inner, update);
        return;
    }
    match update {
        acp::SessionUpdate::AgentMessageChunk(c) => text_chunk(inner, false, c).await,
        acp::SessionUpdate::AgentThoughtChunk(c) => text_chunk(inner, true, c).await,
        acp::SessionUpdate::ToolCall(tc) => tools::tool_call(inner, tc).await,
        acp::SessionUpdate::ToolCallUpdate(u) => tools::tool_call_update(inner, u).await,
        acp::SessionUpdate::Plan(p) => plan(inner, p).await,
        acp::SessionUpdate::UsageUpdate(u) => usage(inner, u).await,
        acp::SessionUpdate::SessionInfoUpdate(i) => session_info(inner, i).await,
        u @ (acp::SessionUpdate::AvailableCommandsUpdate(_)
        | acp::SessionUpdate::CurrentModeUpdate(_)
        | acp::SessionUpdate::ConfigOptionUpdate(_)) => {
            let before = inner.st().session_config();
            let caps_changed = record(inner, u);
            let config_moved = inner.st().session_config() != before;
            if caps_changed || config_moved {
                config_changed(inner, caps_changed).await;
            }
        }
        // User message chunks (the server records the user's messages),
        // notices, compaction, subagent and other updates
        // this driver does not map.
        _ => {}
    }
}

/// Records state-only updates; returns whether the capabilities changed.
fn record(inner: &Inner, update: acp::SessionUpdate) -> bool {
    let mut st = inner.st();
    match update {
        acp::SessionUpdate::AvailableCommandsUpdate(c) => {
            let commands: Vec<SlashCommand> = c
                .available_commands
                .iter()
                .map(|c| SlashCommand {
                    name: c.name.trim_start_matches('/').to_owned(),
                    description: (!c.description.is_empty()).then(|| c.description.clone()),
                })
                .collect();
            let changed = commands != st.caps.commands;
            st.caps.commands = commands;
            changed
        }
        acp::SessionUpdate::CurrentModeUpdate(m) => {
            st.config.set_current_mode(&m.current_mode_id.to_string());
            false
        }
        acp::SessionUpdate::ConfigOptionUpdate(c) => {
            st.config.replace_options(&c.config_options);
            st.refresh_config_caps()
        }
        acp::SessionUpdate::UsageUpdate(u) => {
            st.usage.update(&u, false);
            false
        }
        _ => false,
    }
}

/// Sends `config_changed` with the current config, and the capabilities
/// when they changed.
async fn config_changed(inner: &Inner, caps_changed: bool) {
    let (config, caps) = {
        let st = inner.st();
        (st.session_config(), caps_changed.then(|| st.caps.clone()))
    };
    if let Err(e) = inner.emitter.config_changed(config, caps).await {
        tracing::debug!("config_changed not sent: {e}");
    }
}

/// Declares a capability the agent turned out to have, if not yet
/// declared.
async fn upgrade(inner: &Inner, f: impl FnOnce(&mut Capabilities) -> bool) {
    let changed = f(&mut inner.st().caps);
    if changed {
        config_changed(inner, true).await;
    }
}

/// Completes the message and reasoning items being streamed, so the next
/// item starts a new segment.
pub(crate) async fn close_text_items(inner: &Inner) {
    let ids: Vec<String> = {
        let mut st = inner.st();
        [st.message.take(), st.thought.take()]
            .into_iter()
            .flatten()
            .map(|t| t.item_id)
            .collect()
    };
    for id in ids {
        if let Err(e) = inner
            .emitter
            .complete_item(&id, ItemStatus::Completed)
            .await
        {
            tracing::debug!("could not complete `{id}`: {e}");
        }
    }
}

async fn text_chunk(inner: &Inner, thought: bool, chunk: acp::ContentChunk) {
    let text = convert::content_text(&chunk.content);
    if text.is_empty() {
        return;
    }
    if thought {
        upgrade(inner, |c| {
            let missing = c.reasoning == Reasoning::None;
            if missing {
                c.reasoning = Reasoning::Full;
            }
            missing
        })
        .await;
    }
    let message_id = chunk.message_id.map(|m| m.to_string());
    let (close, delta_to, start) = {
        let mut st = inner.st();
        let other = if thought {
            st.message.take()
        } else {
            st.thought.take()
        };
        let mut close: Vec<String> = other.into_iter().map(|t| t.item_id).collect();
        let slot = if thought {
            &mut st.thought
        } else {
            &mut st.message
        };
        let same = slot
            .as_ref()
            .is_some_and(|cur| message_id.is_none() || cur.message_id == message_id);
        if same {
            (close, slot.as_ref().map(|c| c.item_id.clone()), None)
        } else {
            if let Some(old) = slot.take() {
                close.push(old.item_id);
            }
            let id = inner
                .emitter
                .next_id(if thought { "thought" } else { "msg" });
            *slot = Some(TextItem {
                item_id: id.clone(),
                message_id,
            });
            (close, None, Some(id))
        }
    };
    for id in close {
        let _ = inner
            .emitter
            .complete_item(&id, ItemStatus::Completed)
            .await;
    }
    let r = match (delta_to, start) {
        (Some(id), _) => {
            inner
                .emitter
                .item_delta(&id, DeltaChannel::Text, &text)
                .await
        }
        (None, Some(id)) => {
            let body = if thought {
                ItemBody::Reasoning(ReasoningItem {
                    text,
                    summarized: false,
                })
            } else {
                ItemBody::AgentMessage(AgentMessageItem { text })
            };
            let item = DriverItem {
                id,
                parent_id: None,
                status: ItemStatus::InProgress,
                body,
            };
            inner.emitter.item_started(item).await
        }
        _ => Ok(()),
    };
    if let Err(e) = r {
        tracing::debug!("text chunk not sent: {e}");
    }
}

async fn plan(inner: &Inner, p: acp::Plan) {
    upgrade(inner, |c| !std::mem::replace(&mut c.plan, true)).await;
    let body = ItemBody::Plan(PlanItem {
        entries: convert::plan_entries(&p.entries),
    });
    enum Act {
        Once(String),
        Start(String),
        Update(String),
    }
    let act = {
        let mut st = inner.st();
        if st.turn.is_none() {
            Act::Once(inner.emitter.next_id("plan"))
        } else if let Some(id) = st.plan_item.clone() {
            Act::Update(id)
        } else {
            let id = inner.emitter.next_id("plan");
            st.plan_item = Some(id.clone());
            Act::Start(id)
        }
    };
    let item = |id: String, status| DriverItem {
        id,
        parent_id: None,
        status,
        body: body.clone(),
    };
    let r = match act {
        Act::Once(id) => {
            inner
                .emitter
                .item_completed(item(id, ItemStatus::Completed))
                .await
        }
        Act::Start(id) => {
            inner
                .emitter
                .item_started(item(id, ItemStatus::InProgress))
                .await
        }
        Act::Update(id) => {
            let patch = ItemPatch {
                status: None,
                body: Some(body.clone()),
            };
            inner.emitter.item_updated(&id, patch).await
        }
    };
    if let Err(e) = r {
        tracing::debug!("plan not sent: {e}");
    }
}

/// `session_info_update`: the agent named the session. Its first title that
/// is not empty is sent as `session_title` (with no usage: the agent made it
/// anyway), when the session is new and was not opened with a title. Later
/// titles, a cleared title (`null`) and the timestamp are ignored.
async fn session_info(inner: &Inner, info: acp::SessionInfoUpdate) {
    let Some(title) = info.title.take() else {
        return;
    };
    let title = title.trim();
    if title.is_empty() || !std::mem::take(&mut inner.st().may_name) {
        return;
    }
    if let Err(e) = inner.emitter.session_title(title.to_owned(), None).await {
        tracing::debug!("session_title not sent: {e}");
    }
}

/// Declares `usage: per_turn` once an agent sends per-turn token counts.
pub(crate) async fn declare_per_turn_usage(inner: &Inner) {
    upgrade(inner, |c| {
        let missing = !matches!(c.usage, UsageDetail::PerTurn | UsageDetail::PerModel);
        if missing {
            c.usage = UsageDetail::PerTurn;
        }
        missing
    })
    .await;
}

async fn usage(inner: &Inner, u: acp::UsageUpdate) {
    if meta_tokens(u.meta.as_ref()).is_some() {
        declare_per_turn_usage(inner).await;
    }
    let usage = {
        let mut st = inner.st();
        let in_turn = st.turn.is_some();
        st.usage.update(&u, in_turn);
        let caps = st.caps.clone();
        if in_turn {
            st.usage.current(&caps)
        } else {
            None
        }
    };
    if let Some(usage) = usage
        && let Err(e) = inner.emitter.usage(usage).await
    {
        tracing::debug!("usage not sent: {e}");
    }
}
