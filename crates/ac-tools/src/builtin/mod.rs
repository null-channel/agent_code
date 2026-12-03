//! The built-in tools: `read`, `write`, `edit`, `glob`, `grep`, `bash`,
//! `web_fetch` and `todo`.
//!
//! `task` (run a subagent) needs the loop itself and belongs to `ac-agent`.

mod bash;
mod diff;
mod edit;
mod glob;
mod grep;
mod net_guard;
mod process;
mod read;
mod todo;
mod web_fetch;
mod write;

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;

pub use bash::{BashConfig, BashTool};
pub use edit::EditTool;
pub use glob::GlobTool;
pub use grep::GrepTool;
pub use read::ReadTool;
pub use todo::TodoTool;
pub use web_fetch::{WebFetchConfig, WebFetchTool};
pub use write::WriteTool;

use crate::result::ToolResult;
use crate::tool::Tool;

/// Every built-in tool with default settings, in a fixed order.
pub fn builtin_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ReadTool::default()),
        Arc::new(WriteTool),
        Arc::new(EditTool),
        Arc::new(GlobTool::default()),
        Arc::new(GrepTool::default()),
        Arc::new(BashTool::default()),
        Arc::new(WebFetchTool::default()),
        Arc::new(TodoTool),
    ]
}

/// Deserialize already-validated input into the tool's input type.
fn parse<T: DeserializeOwned>(input: Value) -> Result<T, ToolResult> {
    serde_json::from_value(input).map_err(|e| ToolResult::error(format!("Invalid input: {e}")))
}
