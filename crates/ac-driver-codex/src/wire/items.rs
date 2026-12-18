//! `ThreadItem`: the items of a turn, with a fallback for item types this
//! version does not know.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

/// A `ThreadItem`, by its `type` tag. Fields the driver does not read are
/// ignored; an unknown type is kept as [`ThreadItem::Unknown`].
#[derive(Debug, Clone, PartialEq)]
pub enum ThreadItem {
    /// `userMessage`: the server records its own; ignored.
    UserMessage {
        /// Item id.
        id: String,
    },
    /// `agentMessage`.
    AgentMessage {
        /// Item id.
        id: String,
        /// The text so far (final on completion).
        text: String,
        /// Structured questions delivered alongside the Markdown fallback.
        questions: Vec<AsyncUserInputQuestion>,
    },
    /// `plan`: a proposed plan as text (shown as an agent message).
    Plan {
        /// Item id.
        id: String,
        /// The text.
        text: String,
    },
    /// `reasoning`.
    Reasoning {
        /// Item id.
        id: String,
        /// Summary parts.
        summary: Vec<String>,
        /// Raw reasoning parts.
        content: Vec<String>,
    },
    /// `commandExecution`.
    CommandExecution(CommandExecution),
    /// `fileChange`.
    FileChange(FileChange),
    /// `mcpToolCall`.
    McpToolCall(McpToolCall),
    /// `webSearch`.
    WebSearch {
        /// Item id.
        id: String,
        /// The query.
        query: String,
    },
    /// `imageView`.
    ImageView {
        /// Item id.
        id: String,
        /// The image's path.
        path: String,
    },
    /// `contextCompaction`.
    ContextCompaction {
        /// Item id.
        id: String,
    },
    /// `enteredReviewMode` / `exitedReviewMode`.
    ReviewMode {
        /// Item id.
        id: String,
        /// True when entering.
        entered: bool,
        /// What is reviewed.
        review: String,
    },
    /// Item types with no user-visible meaning for us (`hookPrompt`,
    /// `functionCallOutput`).
    Hidden {
        /// Item id.
        id: String,
    },
    /// A snapshot of a child thread in the parent timeline.
    Activity(Activity),
    /// A delegation or coordination call. Preserve its original input for inspection.
    Collaboration(Collaboration, Value),
    /// Any other type (`dynamicToolCall`, `sleep`, `imageGeneration`, and types added
    /// later), shown as a generic tool call.
    Unknown {
        /// Item id.
        id: String,
        /// The `type` tag.
        kind: String,
        /// The whole item.
        raw: Value,
    },
}

/// A `subAgentActivity` item.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub(crate) id: String,
    pub(crate) agent_thread_id: String,
    pub(crate) agent_path: String,
    pub(crate) kind: String,
    pub(crate) model: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
}

/// A `collabAgentToolCall` reports the operation and the children separately.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collaboration {
    pub(crate) id: String,
    pub(crate) tool: String,
    pub(crate) status: String,
    pub(crate) prompt: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
    #[serde(default)]
    pub(crate) receiver_thread_ids: Vec<String>,
    #[serde(default)]
    pub(crate) agents_states: BTreeMap<String, AgentState>,
}

/// Last known child state.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentState {
    pub(crate) status: String,
    pub(crate) message: Option<String>,
}

/// One question in an asynchronous agent message.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AsyncUserInputQuestion {
    /// The question to display.
    pub title: String,
    /// Suggested replies, if any.
    pub options: Option<Vec<String>>,
}

/// `commandExecution` fields.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CommandExecution {
    /// Item id.
    pub id: String,
    /// The command line.
    pub command: String,
    /// Working directory.
    pub cwd: Option<String>,
    /// `inProgress`, `completed`, `failed`, `declined`.
    pub status: String,
    /// Combined output, on completion.
    pub aggregated_output: Option<String>,
    /// Exit code, on completion.
    pub exit_code: Option<i32>,
    /// Parsed actions (`read`, `listFiles`, `search`, `unknown`).
    pub command_actions: Vec<Value>,
}

/// `fileChange` fields.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileChange {
    /// Item id.
    pub id: String,
    /// The changes.
    pub changes: Vec<FileUpdateChange>,
    /// `inProgress`, `completed`, `failed`, `declined`.
    pub status: String,
}

/// `FileUpdateChange`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FileUpdateChange {
    /// The file.
    pub path: String,
    /// `{type: add | delete | update, move_path?}`.
    pub kind: Value,
    /// The unified diff.
    pub diff: String,
}

impl FileUpdateChange {
    /// `add`, `delete`, `update` or whatever Codex sent.
    pub fn kind_tag(&self) -> &str {
        self.kind.get("type").and_then(Value::as_str).unwrap_or("")
    }

    /// The destination of a move.
    pub fn move_path(&self) -> Option<&str> {
        self.kind.get("move_path").and_then(Value::as_str)
    }
}

/// `mcpToolCall` fields.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpToolCall {
    /// Item id.
    pub id: String,
    /// The MCP server.
    pub server: String,
    /// The tool.
    pub tool: String,
    /// The arguments.
    pub arguments: Value,
    /// `inProgress`, `completed`, `failed`.
    pub status: String,
    /// The result (`{content: [...]}`).
    pub result: Option<Value>,
    /// The error (`{message}`).
    pub error: Option<Value>,
}

fn str_field(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn str_list(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

impl ThreadItem {
    /// Reads an item from its JSON. `None` when it is not an object with
    /// an `id`.
    pub fn from_value(v: Value) -> Option<Self> {
        let id = v.get("id").and_then(Value::as_str)?.to_owned();
        let kind = str_field(&v, "type");
        Some(match kind.as_str() {
            "userMessage" => Self::UserMessage { id },
            "agentMessage" => Self::AgentMessage {
                id,
                text: str_field(&v, "text"),
                questions: v
                    .get("questions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|q| AsyncUserInputQuestion::deserialize(q).ok())
                    .filter(|q| !q.title.trim().is_empty())
                    .collect(),
            },
            "plan" => Self::Plan {
                id,
                text: str_field(&v, "text"),
            },
            "reasoning" => Self::Reasoning {
                id,
                summary: str_list(&v, "summary"),
                content: str_list(&v, "content"),
            },
            "subAgentActivity" => match Activity::deserialize(&v) {
                Ok(a) => Self::Activity(a),
                Err(_) => Self::Unknown { id, kind, raw: v },
            },
            "collabAgentToolCall" => match Collaboration::deserialize(&v) {
                Ok(c) => Self::Collaboration(c, v),
                Err(_) => Self::Unknown { id, kind, raw: v },
            },
            "commandExecution" => match serde_json::from_value(v.clone()) {
                Ok(c) => Self::CommandExecution(c),
                Err(_) => Self::Unknown { id, kind, raw: v },
            },
            "fileChange" => match serde_json::from_value(v.clone()) {
                Ok(c) => Self::FileChange(c),
                Err(_) => Self::Unknown { id, kind, raw: v },
            },
            "mcpToolCall" => match serde_json::from_value(v.clone()) {
                Ok(c) => Self::McpToolCall(c),
                Err(_) => Self::Unknown { id, kind, raw: v },
            },
            "webSearch" => Self::WebSearch {
                id,
                query: str_field(&v, "query"),
            },
            "imageView" => Self::ImageView {
                id,
                path: str_field(&v, "path"),
            },
            "contextCompaction" => Self::ContextCompaction { id },
            "enteredReviewMode" | "exitedReviewMode" => Self::ReviewMode {
                id,
                entered: kind == "enteredReviewMode",
                review: str_field(&v, "review"),
            },
            "hookPrompt" | "functionCallOutput" => Self::Hidden { id },
            _ => Self::Unknown { id, kind, raw: v },
        })
    }

    /// The item's id.
    pub fn id(&self) -> &str {
        match self {
            Self::UserMessage { id }
            | Self::AgentMessage { id, .. }
            | Self::Plan { id, .. }
            | Self::Reasoning { id, .. }
            | Self::WebSearch { id, .. }
            | Self::ImageView { id, .. }
            | Self::ContextCompaction { id }
            | Self::ReviewMode { id, .. }
            | Self::Hidden { id }
            | Self::Unknown { id, .. } => id,
            Self::Activity(a) => &a.id,
            Self::Collaboration(c, _) => &c.id,
            Self::CommandExecution(c) => &c.id,
            Self::FileChange(c) => &c.id,
            Self::McpToolCall(c) => &c.id,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_known_and_unknown_items() {
        let c = ThreadItem::from_value(json!({
            "type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/w",
            "status": "inProgress", "commandActions": [], "newField": 1
        }));
        assert!(matches!(c, Some(ThreadItem::CommandExecution(ref x)) if x.command == "ls"));
        let u = ThreadItem::from_value(json!({"type": "hologram", "id": "h"}));
        assert!(matches!(u, Some(ThreadItem::Unknown { ref kind, .. }) if kind == "hologram"));
        assert_eq!(ThreadItem::from_value(json!({"type": "x"})), None);
    }
}
