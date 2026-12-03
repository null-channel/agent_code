//! The tool registry: built-ins plus MCP tools, the tool list for a model
//! request, and the one place tools are run.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt as _;
use serde_json::Value;

use crate::builtin::builtin_tools;
use crate::context::ToolContext;
use crate::error::RegistryError;
use crate::result::{OutputLimits, ToolResult};
use crate::tool::{Tool, ToolSpec};
use crate::validate::InputValidator;

/// How long a cancelled tool gets to clean up (kill its processes, cancel
/// its request) before its future is dropped.
const CANCEL_GRACE: Duration = Duration::from_secs(3);

struct Entry {
    tool: Arc<dyn Tool>,
    spec: ToolSpec,
    validator: InputValidator,
}

/// Holds the tools of one session, in a stable order.
pub struct ToolRegistry {
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
    limits: OutputLimits,
}

impl std::fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolRegistry")
            .field("tools", &self.names())
            .field("limits", &self.limits)
            .finish()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
            limits: OutputLimits::default(),
        }
    }

    /// A registry holding every built-in tool with default settings.
    pub fn with_builtins() -> Self {
        let mut r = Self::new();
        for tool in builtin_tools() {
            // Built-in names are distinct, so this cannot fail; ignore rather
            // than panic all the same.
            let _ = r.register(tool);
        }
        r
    }

    /// Set the output limits applied to every result.
    pub fn set_limits(&mut self, limits: OutputLimits) {
        self.limits = limits;
    }

    /// Add a tool at the end of the list. Fails when the name is taken.
    pub fn register(&mut self, tool: Arc<dyn Tool>) -> Result<(), RegistryError> {
        let spec = tool.spec();
        if self.index.contains_key(&spec.name) {
            return Err(RegistryError::DuplicateName(spec.name));
        }
        let validator = InputValidator::new(&spec.input_schema);
        self.index.insert(spec.name.clone(), self.entries.len());
        self.entries.push(Entry {
            tool,
            spec,
            validator,
        });
        Ok(())
    }

    /// Add several tools, sorted by name so the list stays stable across
    /// runs (MCP servers list tools in any order). Returns the names that
    /// were already taken and skipped.
    pub fn register_sorted(&mut self, tools: Vec<Arc<dyn Tool>>) -> Vec<String> {
        let mut tools: Vec<(String, Arc<dyn Tool>)> =
            tools.into_iter().map(|t| (t.spec().name, t)).collect();
        tools.sort_by(|a, b| a.0.cmp(&b.0));
        let mut skipped = Vec::new();
        for (name, tool) in tools {
            if self.register(tool).is_err() {
                skipped.push(name);
            }
        }
        skipped
    }

    /// Remove a tool. Returns it if it was there.
    pub fn remove(&mut self, name: &str) -> Option<Arc<dyn Tool>> {
        let i = self.index.remove(name)?;
        let entry = self.entries.remove(i);
        for idx in self.index.values_mut() {
            if *idx > i {
                *idx -= 1;
            }
        }
        Some(entry.tool)
    }

    /// The tool names, in order.
    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.spec.name.as_str()).collect()
    }

    /// The tool list for a model request, in a stable order: built-ins in
    /// registration order, then whatever was added after.
    pub fn specs(&self) -> Vec<ToolSpec> {
        self.entries.iter().map(|e| e.spec.clone()).collect()
    }

    /// One tool's spec.
    pub fn spec(&self, name: &str) -> Option<&ToolSpec> {
        self.index.get(name).map(|&i| &self.entries[i].spec)
    }

    /// One tool.
    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.index.get(name).map(|&i| &self.entries[i].tool)
    }

    /// The title for a call, for the `tool_call` item.
    pub fn title(&self, name: &str, input: &Value) -> Option<String> {
        self.get(name).and_then(|t| t.title(input))
    }

    /// Run one call: check the input against the schema, run the tool,
    /// handle cancellation and panics, and shorten the output. Never fails:
    /// every problem is a result the model can read.
    pub async fn run(&self, name: &str, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let Some(&i) = self.index.get(name) else {
            return ToolResult::error(format!(
                "There is no tool named `{name}`. Available tools: {}.",
                self.names().join(", ")
            ));
        };
        let entry = &self.entries[i];
        if let Err(msg) = entry.validator.check(&input) {
            return ToolResult::error(format!("{msg}\nCheck the `{name}` tool's input schema."));
        }
        let cancel = cx.cancellation();
        if cancel.is_cancelled() {
            return ToolResult::cancelled();
        }
        let fut = AssertUnwindSafe(entry.tool.run(input, cx)).catch_unwind();
        tokio::pin!(fut);
        let outcome = tokio::select! {
            r = &mut fut => Some(r),
            () = cancel.cancelled() => tokio::time::timeout(CANCEL_GRACE, &mut fut).await.ok(),
        };
        let mut result = match outcome {
            Some(Ok(r)) => r,
            Some(Err(_panic)) => {
                tracing::error!(tool = name, "tool panicked");
                ToolResult::error(format!("The `{name}` tool failed unexpectedly."))
            }
            None => ToolResult::cancelled(),
        };
        result.shorten(self.limits);
        result
    }
}
