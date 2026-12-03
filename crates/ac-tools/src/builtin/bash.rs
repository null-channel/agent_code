//! `bash`: run a shell command in the workspace.

use std::path::PathBuf;
use std::time::Duration;

use ac_protocol::model::{ToolContent, ToolKind, ToolTerminal};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use super::parse;
use super::process::{self, End, Spec};
use crate::context::{Action, Permission, PermissionAsk, ToolContext};
use crate::paths::denial_text;
use crate::result::{ModelPart, ToolOutcome, ToolResult};
use crate::tool::{Tool, ToolSpec};

/// Settings for the `bash` tool.
#[derive(Debug, Clone)]
pub struct BashConfig {
    /// The shell, run as `<shell> -c <command>`.
    pub shell: PathBuf,
    /// Timeout when the input gives none.
    pub default_timeout: Duration,
    /// Largest timeout the input may ask for.
    pub max_timeout: Duration,
    /// Output kept, head and tail, in bytes.
    pub max_output_bytes: usize,
}

impl Default for BashConfig {
    fn default() -> Self {
        Self {
            shell: PathBuf::from("bash"),
            default_timeout: Duration::from_secs(120),
            max_timeout: Duration::from_secs(600),
            max_output_bytes: 64 * 1024,
        }
    }
}

/// The `bash` tool.
#[derive(Debug, Clone, Default)]
pub struct BashTool {
    /// Its settings.
    pub config: BashConfig,
}

impl BashTool {
    /// A `bash` tool with the given settings.
    pub fn new(config: BashConfig) -> Self {
        Self { config }
    }
}

#[derive(Deserialize)]
struct Input {
    command: String,
    timeout_ms: Option<u64>,
}

#[async_trait]
impl Tool for BashTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "bash".to_owned(),
            description: format!(
                "Run a shell command with bash in the workspace root and return its combined \
                 stdout and stderr and exit code. Stdin is empty. The command and everything \
                 it started is killed after the timeout (default {}s, at most {}s). Long \
                 output keeps its start and end.",
                self.config.default_timeout.as_secs(),
                self.config.max_timeout.as_secs()
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "minLength": 1, "description": "The command line."},
                    "timeout_ms": {"type": "integer", "minimum": 1, "description": "Timeout in milliseconds."}
                },
                "required": ["command"],
                "additionalProperties": false
            }),
            kind: ToolKind::Execute,
            read_only: false,
        }
    }

    fn title(&self, input: &Value) -> Option<String> {
        input
            .get("command")
            .and_then(Value::as_str)
            .map(|c| format!("Run `{c}`"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let ask = PermissionAsk {
            action: Action::Execute,
            resource: input.command.clone(),
            outside_workspace: false,
            private_network: false,
            title: format!("Run `{}`", input.command),
        };
        if let Permission::Deny { reason } = cx.permit(ask).await {
            return ToolResult::error(denial_text(&format!("running `{}`", input.command), reason));
        }
        let timeout = input
            .timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(self.config.default_timeout)
            .min(self.config.max_timeout);
        let spec = Spec {
            shell: &self.config.shell,
            command: &input.command,
            cwd: cx.workspace_root(),
            timeout,
            max_output_bytes: self.config.max_output_bytes,
        };
        let on_output = |chunk: &str| cx.output(chunk);
        let out = match process::run(spec, cx.cancellation(), &on_output).await {
            Ok(o) => o,
            Err(e) => return ToolResult::error(format!("Cannot run the command: {e}")),
        };
        let (outcome, status_line) = match (out.end, out.exit_code) {
            (End::Exited, Some(0)) => (ToolOutcome::Success, "[exit code 0]".to_owned()),
            (End::Exited, Some(code)) => (ToolOutcome::Error, format!("[exit code {code}]")),
            (End::Exited, None) => (
                ToolOutcome::Error,
                "[the command was killed by a signal]".to_owned(),
            ),
            (End::TimedOut, _) => (
                ToolOutcome::Error,
                format!(
                    "[timed out after {} ms; the command and its children were killed]",
                    timeout.as_millis()
                ),
            ),
            (End::Cancelled, _) => (
                ToolOutcome::Cancelled,
                "[cancelled; the command and its children were killed]".to_owned(),
            ),
        };
        let mut model = out.output.text.clone();
        if !model.is_empty() && !model.ends_with('\n') {
            model.push('\n');
        }
        model.push_str(&status_line);
        ToolResult {
            outcome,
            content: vec![ToolContent::Terminal(ToolTerminal {
                command: input.command,
                cwd: None,
                output: out.output.text,
                exit_code: out.exit_code,
                truncated: out.output.truncated,
            })],
            model: vec![ModelPart::Text(model)],
            locations: Vec::new(),
            plan: None,
        }
    }
}
