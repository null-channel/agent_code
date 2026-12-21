//! The `task` tool: runs a subagent in a child loop.
//!
//! The child has its own in-memory conversation, starting from the prompt
//! it is given, its definition's system prompt (plus the project's
//! `AGENTS.md` and the environment facts), model and effort (falling back
//! to the caller's), its own agent rules, and a permission mode no looser
//! than the session's. The caller's deny and ask rules (and those it
//! inherited) carry over as a layer the child's own rules cannot lift, so a
//! subagent never runs with fewer restrictions than the agent that started
//! it. Its items carry the `task` call as `parent_id`; its
//! requests go to the same person; its usage counts toward the turn. The
//! final text of its last message is the tool result.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use ac_llm::{ContentBlock, Message};
use ac_protocol::model::{ItemBody, ItemPatch, StopReason};
use ac_tools::{Permission, ToolOutcome, ToolResult};
use serde::Deserialize;
use serde_json::Value;

use crate::agent_loop::{Convo, Loop, LoopEnd};
use crate::config::{parse_effort, stricter};
use crate::prompt::{environment_note, system_prompt};
use crate::rules::{Rule, RuleAction};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskInput {
    agent: String,
    prompt: String,
    #[serde(default)]
    description: Option<String>,
}

impl Loop {
    pub(crate) async fn run_task(&self, input: Value, item_id: &str) -> ToolResult {
        if self.core.settings.provider.is_some() {
            return ToolResult::error("This agent does not run subagents.");
        }
        let input: TaskInput = match serde_json::from_value(input) {
            Ok(i) => i,
            Err(e) => {
                return ToolResult::error(format!(
                    "Invalid input: {e}\nCheck the `task` tool's input schema."
                ));
            }
        };
        let Some(def) = self.subagents.iter().find(|d| d.id == input.agent).cloned() else {
            let known: Vec<&str> = self.subagents.iter().map(|d| d.id.as_str()).collect();
            return ToolResult::error(format!(
                "There is no subagent `{}`. Available: {}.",
                input.agent,
                known.join(", ")
            ));
        };
        let title = match &input.description {
            Some(d) => format!("{}: {d}", def.id),
            None => format!("Run {}", def.id),
        };
        self.set_title(item_id, &title).await;
        if let Permission::Deny { reason } = self
            .permit_action(RuleAction::Task, &def.id, &title, Some(item_id))
            .await
        {
            return ToolResult::error(ac_tools::paths::denial_text(
                &format!("running the subagent {}", def.id),
                reason,
            ));
        }
        let model = def.model.clone().unwrap_or_else(|| self.model.clone());
        if let Err(e) = self.core.resolve_model(&model) {
            return ToolResult::error(format!("The subagent cannot run: {e}"));
        }
        let effort = match &def.effort {
            Some(e) => match parse_effort(e) {
                Ok(e) => Some(e),
                Err(msg) => return ToolResult::error(format!("The subagent cannot run: {msg}")),
            },
            None => self.effort,
        };
        let depth = self.depth + 1;
        let subagents = if depth < self.core.settings.limits.subagent_depth {
            self.subagents.clone()
        } else {
            Vec::new()
        };
        let mcp = match (&def.mcp, &self.mcp_servers) {
            (Some(mine), _) => Some(mine.clone()),
            (None, parent) => parent.clone(),
        };
        let first = Message::user(vec![
            ContentBlock::Text {
                text: environment_note(),
            },
            ContentBlock::Text {
                text: input.prompt.clone(),
            },
        ]);
        let mut child = Loop {
            core: Arc::clone(&self.core),
            convo: Convo::Child(vec![first]),
            model,
            effort,
            system: system_prompt(
                Some(&def.prompt),
                self.core.agents_md.as_deref(),
                &self.core.root,
            ),
            agent_rules: def.permissions.clone(),
            inherited_rules: self.restrictions(),
            // No looser than the caller's own mode request either (a plan
            // mode subagent's subagent stays in plan mode).
            mode_request: match (&self.mode_request, &def.permission_mode) {
                (Some(mine), Some(theirs)) => Some(stricter(mine, theirs)),
                (mine, theirs) => theirs.clone().or_else(|| mine.clone()),
            },
            mcp_servers: mcp,
            subagents,
            parent: Some(item_id.to_owned()),
            cancel: self.cancel.child_token(),
            usage: Arc::clone(&self.usage),
            steerable: false,
            depth,
            plan_item: tokio::sync::Mutex::new(None),
            force_compact: false,
            task: Some(input.prompt.clone()),
            last_size: None,
        };
        let end = run_boxed(&mut child).await;
        child.finish().await;
        let text = if end.final_text.is_empty() {
            "(the subagent gave no answer)".to_owned()
        } else {
            end.final_text.clone()
        };
        match end.stop {
            StopReason::EndTurn => ToolResult::text(text),
            StopReason::Interrupted => ToolResult::cancelled(),
            other => {
                let why = end.error.unwrap_or_else(|| format!("it stopped: {other}"));
                ToolResult::text(format!(
                    "The subagent did not finish ({why}). Its last words:\n{text}"
                ))
                .with_outcome(ToolOutcome::Error)
            }
        }
    }

    /// The rule lists a subagent of this loop inherits: those this loop
    /// inherited and its own agent rules. Only their deny and ask decisions
    /// count for the subagent (see [`crate::rules::Layer::Inherited`]).
    fn restrictions(&self) -> Vec<Vec<Rule>> {
        let mut lists = self.inherited_rules.clone();
        if !self.agent_rules.is_empty() {
            lists.push(self.agent_rules.clone());
        }
        lists
    }

    async fn set_title(&self, item_id: &str, title: &str) {
        let Some(item) = self.core.emitter.item(item_id).await else {
            return;
        };
        if let ItemBody::ToolCall(mut body) = item.body {
            body.tool.title = Some(title.to_owned());
            let patch = ItemPatch {
                status: None,
                body: Some(ItemBody::ToolCall(body)),
            };
            let _ = self.core.emitter.item_updated(item_id, patch).await;
        }
    }
}

/// Runs a loop behind a boxed future, which breaks the type cycle of a loop
/// running a loop.
fn run_boxed(lp: &mut Loop) -> Pin<Box<dyn Future<Output = LoopEnd> + Send + '_>> {
    Box::pin(lp.run())
}
