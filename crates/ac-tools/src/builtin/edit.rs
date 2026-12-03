//! `edit`: exact string replacement in one file.

use ac_protocol::model::ToolKind;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use super::diff::{diff_block, unified_text};
use super::parse;
use crate::context::{Action, Check, ToolContext};
use crate::paths::resolve_and_permit;
use crate::result::ToolResult;
use crate::tool::{Tool, ToolSpec};

/// The `edit` tool.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditTool;

#[derive(Deserialize)]
struct Input {
    path: String,
    old_string: String,
    new_string: String,
    #[serde(default)]
    replace_all: bool,
}

#[async_trait]
impl Tool for EditTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit".to_owned(),
            description: "Replace exact text in a file. `old_string` must appear exactly once \
                          (include enough surrounding lines to make it unique) unless \
                          `replace_all` is true. Whitespace and indentation must match exactly."
                .to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the workspace root or absolute."},
                    "old_string": {"type": "string", "minLength": 1, "description": "The exact text to replace."},
                    "new_string": {"type": "string", "description": "The replacement text."},
                    "replace_all": {"type": "boolean", "description": "Replace every occurrence instead of exactly one.", "default": false}
                },
                "required": ["path", "old_string", "new_string"],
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
            .map(|p| format!("Edit {p}"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        if input.old_string.is_empty() {
            return ToolResult::error(
                "`old_string` is empty. Use the write tool to create a file.",
            );
        }
        if input.old_string == input.new_string {
            return ToolResult::error("`old_string` and `new_string` are the same; nothing to do.");
        }
        let resolved = match resolve_and_permit(cx, Action::Edit, &input.path, "Edit").await {
            Ok(r) => r,
            Err(r) => return r,
        };
        let display = resolved.display.as_str();
        // Editing reads the file: its matches and the diff the model gets
        // reveal content, so the read rules apply too.
        let readable = cx
            .rules()
            .await
            .check(Action::Read, &resolved.path.to_string_lossy());
        if readable == Check::Deny {
            return ToolResult::error(format!(
                "Permission denied: the read rules do not allow reading {display}, which \
                 editing needs. Replace the whole file with `write` if writing it is allowed."
            ));
        }
        match tokio::fs::metadata(&resolved.path).await {
            Ok(m) if !m.is_file() => {
                return ToolResult::error(format!("{display} is not a regular file."));
            }
            Ok(_) => {}
            Err(e) => return ToolResult::error(format!("Cannot read {display}: {e}")),
        }
        let bytes = match tokio::fs::read(&resolved.path).await {
            Ok(b) => b,
            Err(e) => return ToolResult::error(format!("Cannot read {display}: {e}")),
        };
        let Ok(old) = String::from_utf8(bytes) else {
            return ToolResult::error(format!("{display} is not UTF-8 text; it was not edited."));
        };
        let count = old.matches(input.old_string.as_str()).count();
        if count == 0 {
            return ToolResult::error(format!(
                "`old_string` was not found in {display}. Read the file and copy the text exactly, \
                 including whitespace."
            ));
        }
        if count > 1 && !input.replace_all {
            return ToolResult::error(format!(
                "`old_string` appears {count} times in {display}. Include more surrounding text \
                 to make it unique, or set `replace_all` to true."
            ));
        }
        let new = if input.replace_all {
            old.replace(&input.old_string, &input.new_string)
        } else {
            old.replacen(&input.old_string, &input.new_string, 1)
        };
        if let Err(e) = tokio::fs::write(&resolved.path, new.as_bytes()).await {
            return ToolResult::error(format!("Cannot write {display}: {e}"));
        }
        let line = old
            .find(input.old_string.as_str())
            .map(|at| old[..at].matches('\n').count() as u32 + 1);
        let block = diff_block(display, &old, &new);
        // A file the rules would ask before reading: the model gets no
        // surrounding lines.
        let shown = if readable == Check::Allow {
            unified_text(&block)
        } else {
            ""
        };
        let model = format!(
            "Edited {display}: replaced {count} occurrence{}.\n{shown}",
            if count == 1 { "" } else { "s" },
        );
        ToolResult::new(vec![block], model).with_location(display, line)
    }
}
