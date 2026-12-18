//! Codex `ThreadItem`s to item bodies.
//!
//! | Codex item           | Ours                                                |
//! |----------------------|-----------------------------------------------------|
//! | `agentMessage`       | `agent_message`                                     |
//! | `plan` (proposed)    | `agent_message` (a plan as prose, not steps)        |
//! | `reasoning`          | `reasoning`, summarised                             |
//! | `commandExecution`   | `tool_call` (`execute`, `read` or `search`) with a `terminal` block |
//! | `fileChange`         | `tool_call` (`edit`, `delete` or `move`) with `diff` blocks |
//! | `mcpToolCall`        | `tool_call` (`mcp`)                                 |
//! | `webSearch`          | `tool_call` (`fetch`)                               |
//! | `imageView`          | `tool_call` (`read`)                                |
//! | `contextCompaction`  | `notice` (`compaction`)                             |
//! | review mode markers  | `notice` (`other`)                                  |
//! | anything else        | `tool_call` (`other`) named after the item type     |
//!
//! `userMessage`, `hookPrompt` and `functionCallOutput` are not shown.

use ac_protocol::model::{
    AgentMessageItem, ItemBody, ItemStatus, NoticeCode, NoticeItem, NoticeLevel, ReasoningItem,
    ToolCallItem, ToolContent, ToolDiff, ToolInfo, ToolKind, ToolLocation, ToolTerminal,
};
use serde_json::{Value, json};

use crate::wire::items::{CommandExecution, FileUpdateChange, McpToolCall, ThreadItem};

/// Codex's status string as an item status.
pub fn status(s: &str) -> ItemStatus {
    match s {
        "completed" => ItemStatus::Completed,
        "failed" => ItemStatus::Failed,
        "declined" | "cancelled" | "interrupted" => ItemStatus::Cancelled,
        _ => ItemStatus::InProgress,
    }
}

fn tool(
    name: &str,
    kind: ToolKind,
    title: Option<String>,
    input: Option<Value>,
    content: Vec<ToolContent>,
    locations: Vec<ToolLocation>,
) -> ItemBody {
    ItemBody::ToolCall(ToolCallItem {
        tool: ToolInfo {
            name: name.to_owned(),
            kind,
            title,
        },
        input,
        content,
        locations,
    })
}

/// The body and status of a Codex item; `None` for items not shown.
///
/// `prev` is the body accumulated so far (deltas included). Delta-fed
/// fields Codex leaves empty keep it: message text, reasoning text and
/// command output.
pub fn map_item(item: &ThreadItem, prev: Option<&ItemBody>) -> Option<(ItemBody, ItemStatus)> {
    let in_progress = ItemStatus::InProgress;
    Some(match item {
        ThreadItem::UserMessage { .. } | ThreadItem::Hidden { .. } => return None,
        ThreadItem::AgentMessage { text, .. } | ThreadItem::Plan { text, .. } => {
            let text = match (text.is_empty(), prev) {
                (true, Some(ItemBody::AgentMessage(p))) => p.text.clone(),
                _ => text.clone(),
            };
            (
                ItemBody::AgentMessage(AgentMessageItem { text }),
                in_progress,
            )
        }
        ThreadItem::Reasoning {
            summary, content, ..
        } => {
            let (text, summarized) = if !summary.is_empty() {
                (summary.join("\n\n"), true)
            } else if !content.is_empty() {
                (content.join("\n\n"), false)
            } else {
                match prev {
                    Some(ItemBody::Reasoning(p)) => (p.text.clone(), p.summarized),
                    _ => (String::new(), true),
                }
            };
            (
                ItemBody::Reasoning(ReasoningItem { text, summarized }),
                in_progress,
            )
        }
        ThreadItem::CommandExecution(c) => (command(c, prev), status(&c.status)),
        ThreadItem::FileChange(f) => (file_change(&f.changes), status(&f.status)),
        ThreadItem::McpToolCall(m) => (mcp(m), status(&m.status)),
        ThreadItem::WebSearch { query, .. } => (
            tool(
                "web_search",
                ToolKind::Fetch,
                (!query.is_empty()).then(|| format!("Search the web for `{query}`")),
                Some(json!({ "query": query })),
                vec![],
                vec![],
            ),
            in_progress,
        ),
        ThreadItem::ImageView { path, .. } => (
            tool(
                "view_image",
                ToolKind::Read,
                Some(format!("View {path}")),
                Some(json!({ "path": path })),
                vec![],
                vec![ToolLocation {
                    path: path.clone(),
                    line: None,
                }],
            ),
            in_progress,
        ),
        ThreadItem::ContextCompaction { .. } => (
            notice(NoticeCode::Compaction, "Older context was summarised."),
            in_progress,
        ),
        ThreadItem::ReviewMode {
            entered, review, ..
        } => {
            let text = if *entered {
                format!("Review started: {review}")
            } else {
                format!("Review finished: {review}")
            };
            (notice(NoticeCode::Other, &text), in_progress)
        }
        // Child lifetimes are emitted separately by the session pump. Keep
        // the operation (e.g. a wait on several agents) in the audit trail.
        ThreadItem::Activity(_) => return None,
        ThreadItem::Collaboration(c, raw) => (
            tool(
                &c.tool,
                ToolKind::Other,
                None,
                Some(raw.clone()),
                vec![],
                vec![],
            ),
            status(&c.status),
        ),
        ThreadItem::Unknown { kind, raw, .. } => {
            let st = raw
                .get("status")
                .and_then(Value::as_str)
                .map(status)
                .unwrap_or(in_progress);
            (
                tool(
                    kind,
                    ToolKind::Other,
                    None,
                    Some(raw.clone()),
                    vec![],
                    vec![],
                ),
                st,
            )
        }
    })
}

/// A notice body.
pub fn notice(code: NoticeCode, text: &str) -> ItemBody {
    ItemBody::Notice(NoticeItem {
        level: NoticeLevel::Info,
        code,
        text: text.to_owned(),
    })
}

fn command(c: &CommandExecution, prev: Option<&ItemBody>) -> ItemBody {
    let action = |a: &Value| {
        a.get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let actions: Vec<String> = c.command_actions.iter().map(action).collect();
    let kind = match prev {
        // The completed item may leave the parsed actions out: keep the
        // kind the item started with.
        Some(ItemBody::ToolCall(t)) if actions.is_empty() => t.tool.kind.clone(),
        _ if !actions.is_empty() && actions.iter().all(|a| a == "read") => ToolKind::Read,
        _ if !actions.is_empty() && actions.iter().all(|a| a == "search" || a == "listFiles") => {
            ToolKind::Search
        }
        _ => ToolKind::Execute,
    };
    let prev_output = match prev {
        Some(ItemBody::ToolCall(t)) => t.content.iter().rev().find_map(|b| match b {
            ToolContent::Terminal(term) => Some(term.output.clone()),
            _ => None,
        }),
        _ => None,
    };
    let output = match &c.aggregated_output {
        Some(o) if !o.is_empty() => o.clone(),
        _ => prev_output.unwrap_or_default(),
    };
    tool(
        "shell",
        kind,
        Some(format!("Run `{}`", c.command)),
        Some(json!({ "command": c.command, "cwd": c.cwd })),
        vec![ToolContent::Terminal(ToolTerminal {
            command: c.command.clone(),
            cwd: c.cwd.clone(),
            output,
            exit_code: c.exit_code,
            truncated: false,
        })],
        vec![],
    )
}

/// Lines added and removed in a unified diff.
pub fn count_diff(diff: &str) -> (u32, u32) {
    let (mut added, mut removed) = (0u32, 0u32);
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    (added, removed)
}

/// The tool call body for a set of file changes.
pub fn file_change(changes: &[FileUpdateChange]) -> ItemBody {
    let kinds: Vec<&str> = changes.iter().map(FileUpdateChange::kind_tag).collect();
    let kind = if changes.iter().any(|c| c.move_path().is_some()) {
        ToolKind::Move
    } else if !kinds.is_empty() && kinds.iter().all(|k| *k == "delete") {
        ToolKind::Delete
    } else {
        ToolKind::Edit
    };
    let title = match changes {
        [] => None,
        [one] => Some(format!("Edit {}", one.path)),
        many => Some(format!("Edit {} files", many.len())),
    };
    let content = changes
        .iter()
        .map(|c| {
            let (added, removed) = count_diff(&c.diff);
            ToolContent::Diff(ToolDiff {
                path: c.move_path().unwrap_or(&c.path).to_owned(),
                unified: c.diff.clone(),
                added,
                removed,
                truncated: false,
            })
        })
        .collect();
    let locations = changes
        .iter()
        .map(|c| ToolLocation {
            path: c.move_path().unwrap_or(&c.path).to_owned(),
            line: None,
        })
        .collect();
    let input = json!({
        "changes": changes.iter().map(|c| json!({"path": c.path, "kind": c.kind})).collect::<Vec<_>>()
    });
    tool("apply_patch", kind, title, Some(input), content, locations)
}

fn mcp(m: &McpToolCall) -> ItemBody {
    let mut content = Vec::new();
    if let Some(blocks) = m
        .result
        .as_ref()
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
    {
        for b in blocks {
            match b.get("text").and_then(Value::as_str) {
                Some(t) => content.push(ToolContent::text(t)),
                None => content.push(ToolContent::text(b.to_string())),
            }
        }
    }
    if let Some(msg) = m
        .error
        .as_ref()
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
    {
        content.push(ToolContent::text(msg));
    }
    let name = format!("{}/{}", m.server, m.tool);
    tool(
        &name,
        ToolKind::Mcp,
        Some(format!("Call {name}")),
        Some(m.arguments.clone()),
        content,
        vec![],
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn counts_diff_lines() {
        assert_eq!(count_diff("--- a\n+++ b\n@@\n-x\n+y\n+z\n ctx"), (2, 1));
    }

    #[test]
    fn command_output_falls_back_to_what_streamed() {
        let item = ThreadItem::from_value(json!({
            "type": "commandExecution", "id": "c", "command": "cat a", "status": "completed",
            "commandActions": [{"type": "read", "command": "cat a", "name": "a", "path": "a"}],
            "exitCode": 0
        }))
        .unwrap();
        let prev = tool(
            "shell",
            ToolKind::Read,
            None,
            None,
            vec![ToolContent::Terminal(ToolTerminal {
                command: "cat a".into(),
                cwd: None,
                output: "streamed".into(),
                exit_code: None,
                truncated: false,
            })],
            vec![],
        );
        let (body, st) = map_item(&item, Some(&prev)).unwrap();
        assert_eq!(st, ItemStatus::Completed);
        let ItemBody::ToolCall(t) = body else {
            panic!("not a tool call")
        };
        assert_eq!(t.tool.kind, ToolKind::Read);
        let ToolContent::Terminal(term) = &t.content[0] else {
            panic!("no terminal")
        };
        assert_eq!(term.output, "streamed");
        assert_eq!(term.exit_code, Some(0));
    }
}
