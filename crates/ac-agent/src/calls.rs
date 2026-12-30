//! Running one assistant message's tool calls.
//!
//! Every call gets a result, in call order, so the next request is valid
//! whatever happened: malformed input and unknown tools become error results
//! the model reads, and a call cut short by an interrupt gets a cancelled
//! result. When every call is a registry tool marked read-only and has valid
//! input, the calls run concurrently.

use std::path::Path;
use std::sync::Arc;

use ac_llm::{AssistantTurn, ContentBlock, ToolCall, ToolResultContent};
use ac_protocol::driver::DriverItem;
use ac_protocol::model::{
    ItemBody, ItemPatch, ItemStatus, PlanEntry, PlanItem, ToolContent, ToolTerminal,
};
use ac_tools::{
    Action, Check, ModelPart, Permission, PermissionAsk, RuleCheck, ToolContext, ToolOutcome,
    ToolResult,
};
use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::agent_loop::{CallItems, Loop};
use crate::core::lock;
use crate::rules::{Effect, RuleAction, RuleSet};
use crate::toolset::{Offered, ToolImpl, ToolSet};

/// The [`ToolContext`] of one registry tool call.
struct CallCx<'a> {
    lp: &'a Loop,
    item_id: &'a str,
    cancel: CancellationToken,
    out: mpsc::UnboundedSender<String>,
}

#[async_trait]
impl ToolContext for CallCx<'_> {
    fn workspace_root(&self) -> &Path {
        &self.lp.core.root
    }

    async fn permit(&self, ask: PermissionAsk) -> Permission {
        self.lp.permit(ask, Some(self.item_id)).await
    }

    async fn rules(&self) -> Arc<dyn RuleCheck> {
        Arc::new(Snapshot(self.lp.rules().await))
    }

    fn output(&self, chunk: &str) {
        let _ = self.out.send(chunk.to_owned());
    }

    fn cancellation(&self) -> CancellationToken {
        self.cancel.clone()
    }
}

/// The rules at one moment, for a tool's per-file checks.
struct Snapshot(RuleSet);

impl RuleCheck for Snapshot {
    fn check(&self, action: Action, resource: &str) -> Check {
        match self.0.evaluate(RuleAction::from(action), resource).effect {
            Effect::Allow => Check::Allow,
            Effect::Ask => Check::Ask,
            Effect::Deny => Check::Deny,
        }
    }
}

/// The result block the model gets for a tool result.
fn model_result(call_id: &str, r: &ToolResult) -> ContentBlock {
    let mut content: Vec<ToolResultContent> = r
        .model
        .iter()
        .map(|p| match p {
            ModelPart::Text(text) => ToolResultContent::Text { text: text.clone() },
            ModelPart::Image { media_type, data } => ToolResultContent::Image {
                media_type: media_type.clone(),
                data: data.clone(),
            },
        })
        .collect();
    if content.is_empty() {
        content.push(ToolResultContent::Text {
            text: "(no output)".to_owned(),
        });
    }
    ContentBlock::ToolResult {
        call_id: call_id.to_owned(),
        content,
        is_error: r.outcome != ToolOutcome::Success,
    }
}

fn status_of(o: ToolOutcome) -> ItemStatus {
    match o {
        ToolOutcome::Success => ItemStatus::Completed,
        ToolOutcome::Error => ItemStatus::Failed,
        ToolOutcome::Cancelled => ItemStatus::Cancelled,
    }
}

impl Loop {
    /// Runs the calls of `turn` and returns their results, in call order.
    pub(crate) async fn run_calls(
        &self,
        turn: &AssistantTurn,
        items: &CallItems,
        tools: &ToolSet,
    ) -> Vec<ContentBlock> {
        lock(&self.usage).add_tool_calls(turn.tool_calls.len() as u64);
        let parallel = turn.tool_calls.len() > 1
            && turn.tool_calls.iter().all(|c| {
                c.input.is_ok()
                    && tools
                        .by_model(&c.name)
                        .is_some_and(|t| t.imp == ToolImpl::Registry && t.spec.read_only)
            });
        if parallel {
            let runs = turn
                .tool_calls
                .iter()
                .map(|c| self.run_call(c, items, tools));
            return futures::future::join_all(runs).await;
        }
        let mut out = Vec::new();
        for c in &turn.tool_calls {
            out.push(self.run_call(c, items, tools).await);
        }
        out
    }

    async fn run_call(&self, call: &ToolCall, items: &CallItems, tools: &ToolSet) -> ContentBlock {
        let item_id = match items.get(&call.id) {
            Some(id) => id.clone(),
            None => self.core.next_id(),
        };
        let input = match &call.input {
            Ok(v) => v.clone(),
            Err(problem) => {
                let r = ToolResult::error(problem.to_string());
                self.complete_call(&item_id, &r).await;
                return problem.error_result(&call.id);
            }
        };
        let result = match tools.by_model(&call.name) {
            _ if self.cancel.is_cancelled() => ToolResult::cancelled(),
            None => ToolResult::error(format!(
                "There is no tool named `{}` available now. Use one of: {}.",
                call.name,
                tools
                    .tools
                    .iter()
                    .map(|t| t.model_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Some(tool) => self.run_tool(tool, input, &item_id).await,
        };
        self.complete_call(&item_id, &result).await;
        model_result(&call.id, &result)
    }

    async fn run_tool(&self, tool: &Offered, input: Value, item_id: &str) -> ToolResult {
        match tool.imp {
            ToolImpl::Access => self.request_access(input, item_id).await,
            ToolImpl::Question => self.ask_questions(input, item_id).await,
            ToolImpl::Task => self.run_task(input, item_id).await,
            ToolImpl::Registry => {
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                let cancel = self.cancel.child_token();
                let name = tool.spec.name.clone();
                let run = async {
                    let cx = CallCx {
                        lp: self,
                        item_id,
                        cancel,
                        out: tx,
                    };
                    let r = self.core.tools.run(&name, input, &cx).await;
                    drop(cx);
                    r
                };
                let forward = async {
                    let mut first = true;
                    while let Some(chunk) = rx.recv().await {
                        if first {
                            first = false;
                            self.add_terminal(item_id).await;
                        }
                        let _ = self
                            .core
                            .emitter
                            .item_delta(item_id, ac_protocol::model::DeltaChannel::Output, &chunk)
                            .await;
                    }
                };
                let (result, ()) = tokio::join!(run, forward);
                if let Some(plan) = &result.plan {
                    self.show_plan(plan.clone()).await;
                }
                result
            }
        }
    }

    /// Gives a call's item a terminal block for streamed output.
    async fn add_terminal(&self, item_id: &str) {
        let Some(item) = self.core.emitter.item(item_id).await else {
            return;
        };
        let ItemBody::ToolCall(mut body) = item.body else {
            return;
        };
        let command = body
            .input
            .as_ref()
            .and_then(|i| i.get("command"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| body.tool.title.clone())
            .unwrap_or_else(|| body.tool.name.clone());
        body.content.push(ToolContent::Terminal(ToolTerminal {
            command,
            cwd: None,
            output: String::new(),
            exit_code: None,
            truncated: false,
        }));
        let patch = ItemPatch {
            status: None,
            body: Some(ItemBody::ToolCall(body)),
        };
        let _ = self.core.emitter.item_updated(item_id, patch).await;
    }

    /// Completes a call's item with the result's content and status.
    async fn complete_call(&self, item_id: &str, r: &ToolResult) {
        let Some(item) = self.core.emitter.item(item_id).await else {
            return;
        };
        let ItemBody::ToolCall(mut body) = item.body else {
            return;
        };
        if !r.content.is_empty() {
            body.content = r.content.clone();
        }
        if !r.locations.is_empty() {
            body.locations = r.locations.clone();
        }
        let done = DriverItem {
            id: item_id.to_owned(),
            parent_id: item.parent_id,
            status: status_of(r.outcome),
            body: ItemBody::ToolCall(body),
        };
        let _ = self.core.emitter.item_completed(done).await;
    }

    /// Shows the plan: starts the loop's plan item, or updates it.
    async fn show_plan(&self, entries: Vec<PlanEntry>) {
        let body = ItemBody::Plan(PlanItem { entries });
        let mut slot = self.plan_item.lock().await;
        match slot.as_ref() {
            Some(id) => {
                let patch = ItemPatch {
                    status: None,
                    body: Some(body),
                };
                let _ = self.core.emitter.item_updated(id, patch).await;
            }
            None => {
                let id = self.core.next_id();
                let item = DriverItem {
                    id: id.clone(),
                    parent_id: self.parent.clone(),
                    status: ItemStatus::InProgress,
                    body,
                };
                if self.core.emitter.item_started(item).await.is_ok() {
                    *slot = Some(id);
                }
            }
        }
    }
}
