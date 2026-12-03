//! `ac-tools`: built-in tools and the MCP client for the native loop.
//!
//! Owner: C12 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` section 8.2.
//!
//! # Map
//!
//! - [`Tool`] and [`ToolSpec`]: what a tool is.
//! - [`ToolContext`]: what a running tool gets from the loop: the workspace
//!   root, [`ToolContext::permit`] for an [`Action`] on a resource, streamed
//!   output, cancellation.
//! - [`ToolResult`]: protocol tool content blocks for clients plus the
//!   [`ModelPart`]s the model sees; large output is shortened to its head and
//!   tail and marked `truncated`.
//! - [`ToolRegistry`]: holds built-ins and MCP tools, produces the tool list
//!   for a model request, and runs calls (schema validation first, output
//!   limits after, cancellation and panics turned into results).
//! - [`builtin`]: `read`, `write`, `edit`, `glob`, `grep`, `bash`,
//!   `web_fetch`, `todo`.
//! - [`mcp`]: the MCP client (stdio and streamable HTTP).
//!
//! # Using it from the loop
//!
//! ```no_run
//! # async fn demo(cx: &dyn ac_tools::ToolContext) {
//! use ac_tools::ToolRegistry;
//! let registry = ToolRegistry::with_builtins();
//! let tools = registry.specs(); // for the model request
//! let result = registry
//!     .run("read", serde_json::json!({"path": "src/lib.rs"}), cx)
//!     .await;
//! # let _ = (tools, result);
//! # }
//! ```

pub mod builtin;
mod context;
mod error;
pub mod mcp;
pub mod paths;
mod registry;
mod result;
pub mod shorten;
mod tool;
mod validate;

pub use context::{Action, Check, Permission, PermissionAsk, RuleCheck, ToolContext};
pub use error::{McpError, RegistryError};
pub use registry::ToolRegistry;
pub use result::{ModelPart, OutputLimits, ToolOutcome, ToolResult};
pub use tool::{Tool, ToolSpec};
pub use validate::InputValidator;
