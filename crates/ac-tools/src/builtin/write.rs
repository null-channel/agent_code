//! `write`: create or overwrite a file.

use ac_protocol::model::ToolKind;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use super::diff::diff_block;
use super::parse;
use crate::context::{Action, ToolContext};
use crate::paths::resolve_and_permit;
use crate::result::ToolResult;
use crate::tool::{Tool, ToolSpec};

/// The `write` tool.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteTool;

#[derive(Deserialize)]
struct Input {
    path: String,
    content: String,
}

#[async_trait]
impl Tool for WriteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write".to_owned(),
            description: "Write a file, replacing it if it exists. Missing parent directories \
                          are created. Prefer `edit` for changing part of an existing file."
                .to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the workspace root or absolute."},
                    "content": {"type": "string", "description": "The complete new content."}
                },
                "required": ["path", "content"],
                "additionalProperties": false
            }),
            kind: ToolKind::Edit,
            read_only: false,
        }
    }

    fn title(&self, input: &Value) -> Option<String> {
        input
            .get("path")
            .and_then(Value::as_str)
            .map(|p| format!("Write {p}"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let resolved = match resolve_and_permit(cx, Action::Edit, &input.path, "Write").await {
            Ok(r) => r,
            Err(r) => return r,
        };
        let display = resolved.display.as_str();
        let old = match tokio::fs::metadata(&resolved.path).await {
            Ok(m) if m.is_dir() => {
                return ToolResult::error(format!("{display} is a directory."));
            }
            Ok(m) if !m.is_file() => {
                return ToolResult::error(format!("{display} is not a regular file."));
            }
            Ok(_) => match tokio::fs::read(&resolved.path).await {
                Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()),
                Err(e) => return ToolResult::error(format!("Cannot read {display}: {e}")),
            },
            Err(_) => None,
        };
        if let Some(parent) = resolved.path.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            return ToolResult::error(format!("Cannot create the directory for {display}: {e}"));
        }
        if let Err(e) = tokio::fs::write(&resolved.path, input.content.as_bytes()).await {
            return ToolResult::error(format!("Cannot write {display}: {e}"));
        }
        let verb = if old.is_some() { "Updated" } else { "Created" };
        let block = diff_block(display, old.as_deref().unwrap_or(""), &input.content);
        ToolResult::new(
            vec![block],
            format!("{verb} {display} ({} bytes).", input.content.len()),
        )
        .with_location(display, None)
    }
}
