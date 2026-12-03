//! The [`Tool`] trait and its [`ToolSpec`].

use ac_protocol::model::ToolKind;
use async_trait::async_trait;
use serde_json::Value;

use crate::context::ToolContext;
use crate::result::ToolResult;

/// What the model is told about a tool, plus what clients and the loop need.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    /// The name the model calls it by. Built-ins use plain names (`read`);
    /// MCP tools are `server/tool`.
    pub name: String,
    /// What it does, for the model.
    pub description: String,
    /// JSON Schema for the input (an object schema).
    pub input_schema: Value,
    /// What sort of tool it is; clients render from this.
    pub kind: ToolKind,
    /// True when the tool never changes anything, so the loop may run
    /// several calls at once.
    pub read_only: bool,
}

/// A tool the native loop can call.
///
/// [`crate::ToolRegistry::run`] validates `input` against
/// [`ToolSpec::input_schema`] before calling [`Tool::run`], applies the
/// output limits afterwards and turns cancellation into a cancelled result,
/// so a tool can assume its input has the declared shape.
#[async_trait]
pub trait Tool: Send + Sync {
    /// The tool's description.
    fn spec(&self) -> ToolSpec;

    /// A one-line description of one call for people, for example
    /// ``Run `cargo test` ``. Used as the `tool_call` item's `title`.
    fn title(&self, input: &Value) -> Option<String> {
        let _ = input;
        None
    }

    /// Run the tool. Failures are results with
    /// [`crate::ToolOutcome::Error`], never panics.
    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult;
}
