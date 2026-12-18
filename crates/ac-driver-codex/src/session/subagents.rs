//! Track a child for the duration of the parent's turn. A successful spawn
//! only means that the child was launched. Its outcome comes from activity
//! records or the per-thread states on later coordination calls.

use ac_driver_api::EmitError;
use ac_protocol::driver::DriverItem;
use ac_protocol::model::{
    AgentMessageItem, ItemBody, ItemPatch, ItemStatus, ToolCallItem, ToolContent, ToolInfo,
    ToolKind,
};
use serde_json::json;

use super::{Shared, State};
use crate::wire::items::ThreadItem;

#[derive(Debug)]
pub(super) struct Child {
    id: String,
    finished: bool,
    message: Option<String>,
}

#[derive(Default)]
struct Report<'a> {
    path: Option<&'a str>,
    prompt: Option<&'a str>,
    model: Option<&'a str>,
    effort: Option<&'a str>,
    status: &'a str,
    message: Option<&'a str>,
}

pub(super) async fn observe(
    shared: &Shared,
    st: &mut State,
    item: &ThreadItem,
) -> Result<(), EmitError> {
    match item {
        ThreadItem::Activity(a) => {
            record(
                shared,
                st,
                &a.agent_thread_id,
                Report {
                    path: Some(&a.agent_path),
                    model: a.model.as_deref(),
                    effort: a.reasoning_effort.as_deref(),
                    status: &a.kind,
                    ..Report::default()
                },
            )
            .await?;
        }
        ThreadItem::Collaboration(c, _) => {
            let spawn = c.tool == "spawnAgent";
            let followup = matches!(
                c.tool.as_str(),
                "followupTask" | "sendInput" | "resumeAgent"
            );
            let stop = matches!(c.tool.as_str(), "closeAgent" | "interruptAgent");
            let mut ids = c
                .agents_states
                .keys()
                .collect::<std::collections::BTreeSet<_>>();
            if spawn || ((followup || stop) && c.status == "completed") {
                ids.extend(&c.receiver_thread_ids);
                // A failed spawn may have no assigned child thread.
                if spawn && ids.is_empty() && matches!(c.status.as_str(), "failed" | "interrupted")
                {
                    ids.insert(&c.id);
                }
            }
            for id in ids {
                // A list can include historical children from earlier turns.
                if c.tool == "listAgents" && !st.children.contains_key(id) {
                    continue;
                }
                let state = c.agents_states.get(id);
                let status = state.map_or_else(
                    || match c.status.as_str() {
                        "failed" => "errored",
                        "interrupted" => "interrupted",
                        _ if stop => "interrupted",
                        _ => "running",
                    },
                    |s| &s.status,
                );
                record(
                    shared,
                    st,
                    id,
                    Report {
                        status,
                        prompt: if spawn || followup {
                            c.prompt.as_deref()
                        } else {
                            None
                        },
                        model: c.model.as_deref(),
                        effort: c.reasoning_effort.as_deref(),
                        message: state.and_then(|s| s.message.as_deref()),
                        ..Report::default()
                    },
                )
                .await?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn unique_id(
    em: &ac_driver_api::EventEmitter,
    used: &mut std::collections::HashSet<String>,
    prefix: &str,
) -> String {
    loop {
        let id = em.next_id(prefix);
        if used.insert(id.clone()) {
            return id;
        }
    }
}

async fn record(
    shared: &Shared,
    st: &mut State,
    thread: &str,
    report: Report<'_>,
) -> Result<(), EmitError> {
    if thread.is_empty() || thread == shared.thread_id {
        return Ok(());
    }
    let em = &shared.emitter;
    // A follow-up can put an already finished thread back to work.
    // It is a new invocation, with its own immutable completion.
    if matches!(report.status, "running" | "pendingInit" | "started")
        && st.children.get(thread).is_some_and(|c| c.finished)
    {
        st.children.remove(thread);
    }
    let child = st.children.entry(thread.to_owned()).or_insert_with(|| {
        let id = unique_id(em, &mut st.used_items, "subagent");
        Child {
            id,
            finished: false,
            message: None,
        }
    });
    if !child.finished {
        let prev = em.item(&child.id).await;
        let mut call = match &prev {
            Some(DriverItem {
                body: ItemBody::ToolCall(t),
                ..
            }) => t.clone(),
            _ => ToolCallItem {
                tool: ToolInfo {
                    name: "delegate".into(),
                    kind: ToolKind::Subagent,
                    title: None,
                },
                input: Some(json!({"thread":thread})),
                content: vec![],
                locations: vec![],
            },
        };
        if let Some(input) = call.input.as_mut() {
            if let Some(model) = report.model
                && (report.path.is_some() || input["model"].is_null())
            {
                input["model"] = json!(model);
            }
            if let Some(effort) = report.effort
                && (report.path.is_some() || input["reasoningEffort"].is_null())
            {
                input["reasoningEffort"] = json!(effort);
            }
            if let Some(prompt) = report.prompt
                && input["prompt"].is_null()
            {
                input["prompt"] = json!(prompt);
            }
            if let Some(path) = report.path {
                input["agent"] = json!(path);
            }
            let path = input["agent"].as_str().unwrap_or("Subagent");
            let task = input["prompt"]
                .as_str()
                .and_then(|p| p.lines().next())
                .unwrap_or(thread);
            call.tool.title = Some(format!(
                "{path}: {}",
                task.chars().take(100).collect::<String>()
            ));
        }
        let body = ItemBody::ToolCall(call);
        if let Some(old) = prev {
            if old.body != body {
                em.item_updated(
                    &child.id,
                    ItemPatch {
                        status: None,
                        body: Some(body),
                    },
                )
                .await?;
            }
        } else {
            em.item_started(DriverItem {
                id: child.id.clone(),
                parent_id: None,
                status: ItemStatus::InProgress,
                body,
            })
            .await?;
        }
    }
    // A wait may supply the answer after a completion marker, or repeat it.
    if let Some(message) = report
        .message
        .filter(|s| !s.is_empty() && Some(*s) != child.message.as_deref())
    {
        let id = unique_id(em, &mut st.used_items, "subagent-message");
        em.item_completed(DriverItem {
            id,
            parent_id: Some(child.id.clone()),
            status: ItemStatus::Completed,
            body: ItemBody::AgentMessage(AgentMessageItem {
                text: message.to_owned(),
            }),
        })
        .await?;
        child.message = Some(message.to_owned());
    }
    if !child.finished {
        let status = match report.status {
            "completed" => ItemStatus::Completed,
            "errored" | "notFound" => ItemStatus::Failed,
            "interrupted" | "shutdown" => ItemStatus::Cancelled,
            _ => return Ok(()),
        };
        em.complete_item(&child.id, status).await?;
        child.finished = true;
    }
    Ok(())
}

/// The emitter would mark outstanding items successful on a normal turn
/// end. Close incomplete tracking explicitly, without claiming a result.
pub(super) async fn end_turn(shared: &Shared, st: &State) -> Result<(), EmitError> {
    for child in st.children.values().filter(|c| !c.finished) {
        if let Some(mut item) = shared.emitter.item(&child.id).await {
            if let ItemBody::ToolCall(t) = &mut item.body {
                t.content.push(ToolContent::text(
                    "Tracking ended with the parent turn. No final status was reported.",
                ));
            }
            item.status = ItemStatus::Cancelled;
            shared.emitter.item_completed(item).await?;
        }
    }
    Ok(())
}
