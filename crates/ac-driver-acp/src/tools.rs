//! Tool calls: `tool_call` and `tool_call_update` become `tool_call` items,
//! and terminals embedded in them stream their output into the item.
//!
//! The driver keeps the ACP fields of every tool call and renders the item
//! body from them, so each update can send a complete body. A terminal the
//! agent created through us (`terminal/create`) and embedded in a tool call
//! is polled by a watcher task while the call is in progress; new output is
//! an `output` delta when the terminal is the item's last terminal block,
//! otherwise an update with the whole body.

use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::{TerminalId, TerminalOutput};
use ac_protocol::driver::DriverItem;
use ac_protocol::model::{
    DeltaChannel, ItemBody, ItemPatch, ItemStatus, ToolCallItem, ToolContent, ToolInfo,
};
use agent_client_protocol::v1::schema as acp;
use serde_json::Value;

use crate::convert;
use crate::state::{Inner, State, ToolState};
use crate::updates::close_text_items;

/// How often a watcher polls a terminal.
const POLL: Duration = Duration::from_millis(50);

/// Our item status for an ACP tool status.
fn item_status(s: &acp::ToolCallStatus) -> ItemStatus {
    match s {
        acp::ToolCallStatus::Completed => ItemStatus::Completed,
        acp::ToolCallStatus::Failed => ItemStatus::Failed,
        _ => ItemStatus::InProgress,
    }
}

/// The item body for a tool call.
pub(crate) fn body(st: &State, ts: &ToolState) -> ItemBody {
    let kind = convert::tool_kind(&ts.kind);
    let mut content = convert::tool_content(&ts.content, &st.terminals);
    if content.is_empty()
        && item_status(&ts.status).is_final()
        && let Some(out) = &ts.raw_output
    {
        let text = match out {
            Value::String(s) => s.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_default(),
        };
        if !text.is_empty() {
            content.push(ToolContent::text(text));
        }
    }
    ItemBody::ToolCall(ToolCallItem {
        tool: ToolInfo {
            name: ts.name.clone().unwrap_or_else(|| kind.as_str().to_owned()),
            kind,
            title: (!ts.title.is_empty()).then(|| ts.title.clone()),
        },
        input: ts.raw_input.clone(),
        content,
        locations: convert::locations(&ts.locations),
    })
}

/// What to send after the state changed.
enum Emit {
    Start(DriverItem),
    Update(String, ItemBody),
    Complete(DriverItem),
    Nothing,
}

fn new_tool(item_id: String) -> ToolState {
    ToolState {
        item_id,
        open: true,
        title: String::new(),
        name: None,
        kind: acp::ToolKind::Other,
        status: acp::ToolCallStatus::Pending,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: None,
        raw_output: None,
        watched: Vec::new(),
    }
}

fn apply_fields(ts: &mut ToolState, f: &acp::ToolCallUpdateFields) {
    if let Some(k) = &f.kind {
        ts.kind = *k;
    }
    if let Some(s) = &f.status {
        ts.status = *s;
    }
    if let Some(t) = &f.title {
        ts.title.clone_from(t);
    }
    if let Some(n) = &f.name {
        ts.name = Some(n.clone());
    }
    if let Some(c) = &f.content {
        ts.content.clone_from(c);
    }
    if let Some(l) = &f.locations {
        ts.locations.clone_from(l);
    }
    if let Some(i) = &f.raw_input {
        ts.raw_input = Some(i.clone());
    }
    if let Some(o) = &f.raw_output {
        ts.raw_output = Some(o.clone());
    }
}

/// Applies a tool call (or an update to one) and works out what to emit.
/// Returns the emission and the terminals that need a watcher.
fn upsert(
    inner: &Inner,
    tool_call_id: &str,
    fields: &acp::ToolCallUpdateFields,
    replace: bool,
) -> (Emit, Vec<String>) {
    let mut st = inner.st();
    let mut known = st.tools.get(tool_call_id).map(|t| t.open);
    if replace && known == Some(false) {
        // A new `tool_call` reusing the id of a finished one starts a new
        // item.
        st.tools.remove(tool_call_id);
        known = None;
    }
    let mut ts = match known {
        Some(true) => match st.tools.remove(tool_call_id) {
            Some(t) => t,
            None => return (Emit::Nothing, Vec::new()),
        },
        // Updates after completion are ignored.
        Some(false) => return (Emit::Nothing, Vec::new()),
        None => new_tool(inner.emitter.next_id("tool")),
    };
    if replace {
        let id = std::mem::take(&mut ts.item_id);
        let watched = std::mem::take(&mut ts.watched);
        ts = new_tool(id);
        ts.watched = watched;
    }
    apply_fields(&mut ts, fields);
    let status = item_status(&ts.status);
    let item = DriverItem {
        id: ts.item_id.clone(),
        parent_id: None,
        status: status.clone(),
        body: body(&st, &ts),
    };
    let emit = match (known.is_some(), status.is_final()) {
        (_, true) => Emit::Complete(item),
        (false, false) => Emit::Start(item),
        (true, false) => Emit::Update(item.id, item.body),
    };
    let mut watch = Vec::new();
    if status.is_final() {
        ts.open = false;
    } else {
        for t in convert::terminal_ids(&ts.content) {
            let live = st
                .terminals
                .get(&t)
                .is_some_and(|i| !i.released && !i.exited);
            if live && !ts.watched.contains(&t) {
                ts.watched.push(t.clone());
                watch.push(t);
            }
        }
    }
    st.tools.insert(tool_call_id.to_owned(), ts);
    (emit, watch)
}

async fn send(inner: &Inner, emit: Emit) {
    let r = match emit {
        Emit::Start(item) => inner.emitter.item_started(item).await,
        Emit::Update(id, body) => {
            let patch = ItemPatch {
                status: None,
                body: Some(body),
            };
            inner.emitter.item_updated(&id, patch).await
        }
        Emit::Complete(item) => inner.emitter.item_completed(item).await,
        Emit::Nothing => Ok(()),
    };
    if let Err(e) = r {
        tracing::debug!("tool call event not sent: {e}");
    }
}

fn spawn_watchers(inner: &Arc<Inner>, tool_call_id: &str, terminals: Vec<String>) {
    for t in terminals {
        let task = tokio::spawn(watch(inner.clone(), tool_call_id.to_owned(), t));
        inner.add_task(task);
    }
}

/// A `tool_call` update.
pub(crate) async fn tool_call(inner: &Arc<Inner>, tc: acp::ToolCall) {
    close_text_items(inner).await;
    let _order = inner.tool_emit.lock().await;
    let id = tc.tool_call_id.to_string();
    let fields = acp::ToolCallUpdateFields::new()
        .kind(tc.kind)
        .status(tc.status)
        .title(tc.title)
        .name(tc.name)
        .content(tc.content)
        .locations(tc.locations)
        .raw_input(tc.raw_input)
        .raw_output(tc.raw_output);
    let (emit, watch) = upsert(inner, &id, &fields, true);
    send(inner, emit).await;
    spawn_watchers(inner, &id, watch);
}

/// A `tool_call_update` update.
pub(crate) async fn tool_call_update(inner: &Arc<Inner>, u: acp::ToolCallUpdate) {
    let _order = inner.tool_emit.lock().await;
    let id = u.tool_call_id.to_string();
    let (emit, watch) = upsert(inner, &id, &u.fields, false);
    send(inner, emit).await;
    spawn_watchers(inner, &id, watch);
}

/// Makes sure the tool call a permission request is about has an item, and
/// returns that item's id while it is in progress.
pub(crate) async fn ensure_for_request(
    inner: &Arc<Inner>,
    u: &acp::ToolCallUpdate,
) -> Option<String> {
    let id = u.tool_call_id.to_string();
    let known = inner
        .st()
        .tools
        .get(&id)
        .map(|t| (t.open, t.item_id.clone()));
    match known {
        Some((true, item)) => Some(item),
        Some((false, _)) => None,
        None => {
            close_text_items(inner).await;
            let _order = inner.tool_emit.lock().await;
            let (emit, watch) = upsert(inner, &id, &u.fields, false);
            let started = matches!(emit, Emit::Start(_));
            let item = match &emit {
                Emit::Start(i) => Some(i.id.clone()),
                _ => None,
            };
            send(inner, emit).await;
            spawn_watchers(inner, &id, watch);
            if started { item } else { None }
        }
    }
}

/// Records a terminal's latest output and shows it in the tool call that
/// embeds it, if one is in progress. Returns true once the terminal exited.
pub(crate) async fn apply_output(inner: &Inner, terminal: &str, out: TerminalOutput) -> bool {
    let _order = inner.tool_emit.lock().await;
    let (exited, emit) = {
        let mut st = inner.st();
        let Some(info) = st.terminals.get_mut(terminal) else {
            return true;
        };
        let old = std::mem::replace(&mut info.output, out.output);
        let truncated_changed = info.truncated != out.truncated;
        info.truncated = out.truncated;
        let output_changed = old != info.output || truncated_changed;
        let exit_changed = out.exit.is_some() && !info.exited;
        if let Some(e) = &out.exit {
            info.exited = true;
            info.exit_code = e.exit_code;
        }
        let exited = info.exited;
        let new = info.output.clone();
        let tool = st.tools.values().find(|t| {
            t.open
                && convert::terminal_ids(&t.content)
                    .iter()
                    .any(|i| i == terminal)
        });
        let emit = match tool {
            Some(ts) if output_changed || exit_changed => {
                let is_last = convert::terminal_ids(&ts.content)
                    .last()
                    .map(String::as_str)
                    == Some(terminal);
                if !exit_changed && !truncated_changed && is_last && new.starts_with(&old) {
                    Some((ts.item_id.clone(), Some(new[old.len()..].to_owned()), None))
                } else {
                    Some((ts.item_id.clone(), None, Some(body(&st, ts))))
                }
            }
            _ => None,
        };
        (exited, emit)
    };
    if let Some((item, delta, body)) = emit {
        let r = match (delta, body) {
            (Some(text), _) => {
                inner
                    .emitter
                    .item_delta(&item, DeltaChannel::Output, &text)
                    .await
            }
            (None, Some(body)) => {
                let patch = ItemPatch {
                    status: None,
                    body: Some(body),
                };
                inner.emitter.item_updated(&item, patch).await
            }
            _ => Ok(()),
        };
        if let Err(e) = r {
            tracing::debug!("terminal output not sent: {e}");
        }
    }
    exited
}

/// Polls a terminal while the tool call embedding it is in progress.
async fn watch(inner: Arc<Inner>, tool_call_id: String, terminal: String) {
    let id = TerminalId(terminal.clone());
    loop {
        tokio::time::sleep(POLL).await;
        {
            let st = inner.st();
            let open = st.tools.get(&tool_call_id).is_some_and(|t| t.open);
            let live = st.terminals.get(&terminal).is_some_and(|t| !t.released);
            if !open || !live {
                return;
            }
        }
        let Ok(out) = inner.host.terminal_output(&id).await else {
            return;
        };
        if apply_output(&inner, &terminal, out).await {
            return;
        }
    }
}
