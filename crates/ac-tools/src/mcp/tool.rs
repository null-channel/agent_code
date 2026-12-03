//! An MCP server's tool, exposed as a [`Tool`] named `server/tool`.

use std::sync::Arc;

use ac_protocol::model::{ToolContent, ToolKind};
use async_trait::async_trait;
use rmcp::model::{CallToolResult, ContentBlock, ResourceContents, Tool as McpToolDef};
use serde_json::Value;

use super::connection::McpConnection;
use crate::context::{Action, Permission, PermissionAsk, ToolContext};
use crate::paths::denial_text;
use crate::result::{ModelPart, ToolOutcome, ToolResult};
use crate::tool::{Tool, ToolSpec};

/// A tool provided by an MCP server.
pub struct McpTool {
    conn: Arc<McpConnection>,
    def: McpToolDef,
    name: String,
}

impl std::fmt::Debug for McpTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpTool").field("name", &self.name).finish()
    }
}

impl McpTool {
    /// Wrap one tool of a connected server.
    pub fn new(conn: Arc<McpConnection>, def: McpToolDef) -> Self {
        let name = format!("{}/{}", conn.name(), def.name);
        Self { conn, def, name }
    }

    /// The server's name.
    pub fn server(&self) -> &str {
        self.conn.name()
    }

    /// The tool's name on its server.
    pub fn remote_name(&self) -> &str {
        &self.def.name
    }
}

#[async_trait]
impl Tool for McpTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name.clone(),
            description: self.def.description.as_deref().unwrap_or("").to_owned(),
            input_schema: Value::Object((*self.def.input_schema).clone()),
            kind: ToolKind::Mcp,
            read_only: self
                .def
                .annotations
                .as_ref()
                .and_then(|a| a.read_only_hint)
                .unwrap_or(false),
        }
    }

    fn title(&self, _input: &Value) -> Option<String> {
        Some(match &self.def.title {
            Some(t) => format!("{t} ({})", self.conn.name()),
            None => format!("Call {}", self.name),
        })
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let resource = format!("{}:{}", self.conn.name(), self.def.name);
        let ask = PermissionAsk {
            action: Action::Mcp,
            resource: resource.clone(),
            outside_workspace: false,
            private_network: false,
            title: format!("Call {}", self.name),
        };
        if let Permission::Deny { reason } = cx.permit(ask).await {
            return ToolResult::error(denial_text(&format!("calling {resource}"), reason));
        }
        let arguments = match input {
            Value::Object(map) => Some(map),
            Value::Null => None,
            other => {
                return ToolResult::error(format!(
                    "Invalid input: expected an object, got {other}"
                ));
            }
        };
        let cancel = cx.cancellation();
        let call = self.conn.call_tool(&self.def.name, arguments);
        let result = tokio::select! {
            r = call => r,
            // Dropping the call sends a cancellation to the server.
            () = cancel.cancelled() => return ToolResult::cancelled(),
        };
        match result {
            Ok(r) => convert(r),
            Err(e) => ToolResult::error(format!("{e}")),
        }
    }
}

/// Turn an MCP result into a tool result.
pub(crate) fn convert(r: CallToolResult) -> ToolResult {
    let mut texts: Vec<String> = Vec::new();
    let mut model: Vec<ModelPart> = Vec::new();
    for block in r.content {
        match block {
            ContentBlock::Text(t) => {
                texts.push(t.text.clone());
                model.push(ModelPart::Text(t.text));
            }
            ContentBlock::Image(img) => {
                texts.push(format!("[image, {}]", img.mime_type));
                model.push(ModelPart::Image {
                    media_type: img.mime_type,
                    data: img.data,
                });
            }
            ContentBlock::Audio(a) => {
                let t = format!("[audio, {}; not shown]", a.mime_type);
                texts.push(t.clone());
                model.push(ModelPart::Text(t));
            }
            ContentBlock::Resource(res) => {
                let t = match res.resource {
                    ResourceContents::TextResourceContents { uri, text, .. } => {
                        format!("[resource {uri}]\n{text}")
                    }
                    ResourceContents::BlobResourceContents { uri, mime_type, .. } => format!(
                        "[resource {uri}, {}; binary, not shown]",
                        mime_type.as_deref().unwrap_or("unknown type")
                    ),
                    _ => "[resource of an unknown kind; not shown]".to_owned(),
                };
                texts.push(t.clone());
                model.push(ModelPart::Text(t));
            }
            ContentBlock::ResourceLink(link) => {
                let t = format!("[resource link {} ({})]", link.uri, link.name);
                texts.push(t.clone());
                model.push(ModelPart::Text(t));
            }
            _ => {
                let t = "[content of an unknown type; not shown]".to_owned();
                texts.push(t.clone());
                model.push(ModelPart::Text(t));
            }
        }
    }
    if texts.is_empty()
        && let Some(structured) = &r.structured_content
    {
        let t = structured.to_string();
        texts.push(t.clone());
        model.push(ModelPart::Text(t));
    }
    if texts.is_empty() {
        let t = "(no content)".to_owned();
        texts.push(t.clone());
        model.push(ModelPart::Text(t));
    }
    let outcome = if r.is_error == Some(true) {
        ToolOutcome::Error
    } else {
        ToolOutcome::Success
    };
    ToolResult {
        outcome,
        content: vec![ToolContent::text(texts.join("\n"))],
        model,
        locations: Vec::new(),
        plan: None,
    }
}
