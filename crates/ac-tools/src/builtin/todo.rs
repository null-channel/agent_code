//! `todo`: the agent's plan list.
//!
//! Each call replaces the whole list. The result carries the list in
//! [`ToolResult::plan`], which the loop shows as a `plan` item.

use ac_protocol::model::{PlanEntry, PlanEntryStatus, ToolKind};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use super::parse;
use crate::context::ToolContext;
use crate::result::ToolResult;
use crate::tool::{Tool, ToolSpec};

/// The `todo` tool.
#[derive(Debug, Clone, Copy, Default)]
pub struct TodoTool;

#[derive(Deserialize)]
struct Input {
    todos: Vec<Todo>,
}

#[derive(Deserialize)]
struct Todo {
    text: String,
    status: String,
}

fn status(s: &str) -> PlanEntryStatus {
    match s {
        "in_progress" => PlanEntryStatus::InProgress,
        "completed" => PlanEntryStatus::Completed,
        _ => PlanEntryStatus::Pending,
    }
}

#[async_trait]
impl Tool for TodoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "todo".to_owned(),
            description: "Record your plan as a list of steps and their progress. Each call \
                          replaces the whole list. Keep at most one step `in_progress`, and \
                          mark steps `completed` as soon as they are done."
                .to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": {"type": "string", "minLength": 1},
                                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
                            },
                            "required": ["text", "status"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["todos"],
                "additionalProperties": false
            }),
            kind: ToolKind::Think,
            read_only: true,
        }
    }

    fn title(&self, _input: &Value) -> Option<String> {
        Some("Update the plan".to_owned())
    }

    async fn run(&self, input: Value, _cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let entries: Vec<PlanEntry> = input
            .todos
            .into_iter()
            .map(|t| PlanEntry {
                status: status(&t.status),
                text: t.text,
            })
            .collect();
        let mut text = String::from("Plan updated:");
        if entries.is_empty() {
            text.push_str(" (empty)");
        }
        for e in &entries {
            let mark = match e.status {
                PlanEntryStatus::Completed => "[x]",
                PlanEntryStatus::InProgress => "[>]",
                _ => "[ ]",
            };
            text.push_str(&format!("\n{mark} {}", e.text));
        }
        ToolResult {
            plan: Some(entries),
            ..ToolResult::text(text)
        }
    }
}
