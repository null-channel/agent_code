//! The loop (agents.md section 8.4), shared by a session's turns and by
//! subagents.
//!
//! 1. Compact when the next request would exceed the context budget (also
//!    inside a long turn; see `compact`).
//! 2. Build the request: the stable system prompt, the tool list, history.
//! 3. Stream the model, emitting items and deltas.
//! 4. Append the assistant message as the provider returned it. Run its
//!    tool calls (concurrently when all are read-only), then append all
//!    their results in one user message, with any steering input after
//!    them.
//! 5. Repeat until the model stops without calling a tool.
//!
//! Stop reasons: `end_turn`/`tool_use` go on while there are calls;
//! `pause_turn` sends the request again unchanged; `max_tokens`,
//! `context_window_exceeded` and unknown reasons answer any calls with an
//! error result (their input may be cut off) and go on, or end the turn
//! with `other` and a notice when there are none; `refusal` never runs the
//! calls and ends the turn with `refusal`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ac_llm::{AssistantTurn, ContentBlock, Effort, LlmError, Message, ModelRequest};
use ac_protocol::model::{ItemStatus, NoticeCode, NoticeLevel, PermissionMode, StopReason};
use tokio_util::sync::CancellationToken;

use crate::config::stricter;
use crate::core::{Core, lock};
use crate::rules::{Rule, RuleSet};
use crate::settings::AgentDefinition;
use crate::store::Entry;
use crate::stream::{StreamEnd, Streamer};
use crate::toolset::ToolSet;
use crate::usage::TurnUsage;

/// Retries of a failed model request before the turn fails.
const MAX_RETRIES: u32 = 3;

/// Where a loop keeps its conversation.
pub(crate) enum Convo {
    /// The session's persisted history.
    Session,
    /// A subagent's own history, in memory.
    Child(Vec<Message>),
}

/// How a loop ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoopEnd {
    pub stop: StopReason,
    pub error: Option<String>,
    /// The text of the last assistant message.
    pub final_text: String,
}

impl LoopEnd {
    fn new(stop: StopReason) -> Self {
        Self {
            stop,
            error: None,
            final_text: String::new(),
        }
    }

    fn error(message: String) -> Self {
        Self {
            stop: StopReason::Error,
            error: Some(message),
            final_text: String::new(),
        }
    }
}

/// Tool call id to `tool_call` item id.
pub(crate) type CallItems = HashMap<String, String>;

enum ModelOutcome {
    Turn(Box<AssistantTurn>, CallItems),
    End(LoopEnd),
    TooLong,
}

/// One running loop.
pub(crate) struct Loop {
    pub core: Arc<Core>,
    pub convo: Convo,
    pub model: String,
    pub effort: Option<Effort>,
    pub system: String,
    pub agent_rules: Vec<Rule>,
    /// The deny and ask rules of the agents that started this one (a
    /// subagent); they stay in force whatever its own rules say.
    pub inherited_rules: Vec<Vec<Rule>>,
    /// A permission mode the loop's agent asks for; the stricter of it and
    /// the session's applies.
    pub mode_request: Option<PermissionMode>,
    pub mcp_servers: Option<Vec<String>>,
    pub subagents: Vec<AgentDefinition>,
    pub parent: Option<String>,
    pub cancel: CancellationToken,
    pub usage: Arc<Mutex<TurnUsage>>,
    pub steerable: bool,
    pub depth: u32,
    pub plan_item: tokio::sync::Mutex<Option<String>>,
    pub force_compact: bool,
    /// The text of the request that started this turn (a subagent's
    /// prompt), restated after a summary that cuts inside the turn.
    pub task: Option<String>,
    /// History length and token count of the last request, for estimates.
    pub last_size: Option<(usize, u64)>,
}

/// The text blocks of a message, joined.
pub(crate) fn message_text(m: &Message) -> String {
    m.content
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Error results for calls that were not run.
fn not_run(turn: &AssistantTurn, why: &str) -> Vec<ContentBlock> {
    turn.tool_calls
        .iter()
        .map(|c| ContentBlock::ToolResult {
            call_id: c.id.clone(),
            content: vec![ac_llm::ToolResultContent::Text {
                text: why.to_owned(),
            }],
            is_error: true,
        })
        .collect()
}

/// A random-enough jitter in 0..1 without a random number crate.
fn jitter() -> f64 {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    f64::from(n % 1000) / 1000.0
}

impl Loop {
    /// The permission mode in force for this loop now.
    pub fn mode(&self) -> PermissionMode {
        let session = self.core.mode();
        match &self.mode_request {
            Some(m) => stricter(&session, m),
            None => session,
        }
    }

    pub async fn rules(&self) -> RuleSet {
        self.core
            .rule_set(&self.mode(), &self.inherited_rules, &self.agent_rules)
            .await
    }

    pub fn history(&self) -> Vec<Message> {
        match &self.convo {
            Convo::Session => lock(&self.core.record).history().to_vec(),
            Convo::Child(h) => h.clone(),
        }
    }

    pub async fn append(&mut self, m: Message) {
        match &mut self.convo {
            Convo::Session => self.core.commit(vec![Entry::Message { message: m }]).await,
            Convo::Child(h) => h.push(m),
        }
    }

    /// Starts a new history (compaction): a new generation for a session.
    pub async fn replace_history(&mut self, messages: Vec<Message>) {
        match &mut self.convo {
            Convo::Session => self.core.commit(vec![Entry::Generation { messages }]).await,
            Convo::Child(h) => *h = messages,
        }
    }

    fn take_steer(&self) -> Vec<ContentBlock> {
        if !self.steerable {
            return Vec::new();
        }
        std::mem::take(&mut lock(&self.core.steer).blocks)
    }

    /// Before the turn completes: takes steering that arrived since the
    /// last check, or, when there is none, closes steering for this turn in
    /// the same step, so nothing is accepted that the turn would not read.
    fn take_steer_or_close(&self) -> Vec<ContentBlock> {
        if !self.steerable {
            return Vec::new();
        }
        let mut steer = lock(&self.core.steer);
        if steer.blocks.is_empty() {
            steer.closed = true;
        }
        std::mem::take(&mut steer.blocks)
    }

    pub async fn toolset(&self) -> ToolSet {
        if self.core.questions_only {
            return ToolSet::default();
        }
        let rules = self.rules().await;
        ToolSet::build(
            self.core.tools.specs(),
            &rules,
            self.mcp_servers.as_deref(),
            &self.subagents,
            self.core.settings.allows_builtin(crate::QUESTION),
            self.core.driver.request_access
                && self.parent.is_none()
                && self.core.settings.tools.is_none(),
        )
    }

    /// The output limit for a request.
    pub fn max_output(&self) -> u32 {
        if let Some(n) = self.core.settings.limits.max_output_tokens {
            return n;
        }
        let (_, out) = self.core.driver.limits(&self.model);
        let fallback = if self.core.settings.provider.is_some() {
            crate::models::SCOPED_OUTPUT_TOKENS
        } else {
            32_000
        };
        out.map_or(fallback, |o| o.min(64_000) as u32)
    }

    pub fn request(&self, tools: &ToolSet, messages: Vec<Message>) -> ModelRequest {
        let mut req = ModelRequest::new(String::new(), messages);
        req.system = Some(self.system.clone());
        req.tools = tools.definitions();
        req.effort = self.effort;
        req.max_output_tokens = Some(self.max_output());
        req
    }

    /// Runs the loop to its end.
    pub async fn run(&mut self) -> LoopEnd {
        let mut calls = 0u32;
        let max_calls = self.core.settings.limits.max_model_calls.max(1);
        let mut final_text = String::new();
        let mut too_long_retried = false;
        loop {
            if self.cancel.is_cancelled() {
                return LoopEnd::new(StopReason::Interrupted);
            }
            // The server dropped the event channel: the session is
            // abandoned, so stop instead of calling the model unseen.
            if self.core.emitter.is_dead().await {
                return LoopEnd::new(StopReason::Interrupted);
            }
            if calls >= max_calls {
                let text = format!("Stopped after {calls} model requests in one turn.");
                self.core
                    .notice(
                        self.parent.as_deref(),
                        NoticeLevel::Warning,
                        NoticeCode::Other,
                        text,
                    )
                    .await;
                return LoopEnd {
                    final_text,
                    ..LoopEnd::new(StopReason::MaxTurns)
                };
            }
            let tools = self.toolset().await;
            self.maybe_compact(&tools).await;
            if self.cancel.is_cancelled() {
                return LoopEnd::new(StopReason::Interrupted);
            }
            let history = self.history();
            let history_len = history.len();
            let req = self.request(&tools, history);
            calls += 1;
            let (turn, items) = match self.call_model(req, &tools).await {
                ModelOutcome::Turn(t, items) => (*t, items),
                ModelOutcome::End(end) => return end,
                ModelOutcome::TooLong if !too_long_retried => {
                    too_long_retried = true;
                    self.force_compact = true;
                    continue;
                }
                ModelOutcome::TooLong => {
                    return LoopEnd::error(
                        "the conversation does not fit the model's context window".into(),
                    );
                }
            };
            // A long turn may outgrow the context more than once; each time
            // gets one forced compaction.
            too_long_retried = false;
            if let Some(total) = turn.usage.total_input_tokens() {
                self.last_size = Some((history_len, total + turn.usage.output_tokens.unwrap_or(0)));
            }
            let has_calls = !turn.tool_calls.is_empty();
            let text = message_text(&turn.message);
            if !text.is_empty() {
                final_text = text;
            }
            self.append(turn.message.clone()).await;
            match &turn.stop_reason {
                ac_llm::StopReason::Refusal {
                    category,
                    explanation,
                } => {
                    if has_calls {
                        let results = not_run(&turn, "Not run: the model's reply was declined.");
                        self.answer_unrun(&items).await;
                        self.append(Message::user(results)).await;
                    }
                    let mut text = "The model declined to continue.".to_owned();
                    if let Some(c) = category {
                        text.push_str(&format!(" Category: {c}."));
                    }
                    if let Some(e) = explanation {
                        text.push_str(&format!(" {e}"));
                    }
                    self.core
                        .notice(
                            self.parent.as_deref(),
                            NoticeLevel::Warning,
                            NoticeCode::Other,
                            text,
                        )
                        .await;
                    return LoopEnd {
                        final_text,
                        ..LoopEnd::new(StopReason::Refusal)
                    };
                }
                ac_llm::StopReason::PauseTurn if !has_calls => continue,
                ac_llm::StopReason::MaxTokens
                | ac_llm::StopReason::ContextWindowExceeded
                | ac_llm::StopReason::Other(_) => {
                    let why = match &turn.stop_reason {
                        ac_llm::StopReason::MaxTokens => {
                            "the reply hit the output token limit".to_owned()
                        }
                        ac_llm::StopReason::ContextWindowExceeded => {
                            self.force_compact = true;
                            "the context window filled up".to_owned()
                        }
                        other => format!("the model stopped ({other:?})"),
                    };
                    if has_calls {
                        let msg = format!(
                            "Not run: {why} before this call was complete. Try again, with \
                             smaller input if it was large."
                        );
                        self.answer_unrun(&items).await;
                        let mut blocks = not_run(&turn, &msg);
                        blocks.extend(self.take_steer());
                        self.append(Message::user(blocks)).await;
                        continue;
                    }
                    let text = format!("The turn ended early: {why}.");
                    self.core
                        .notice(
                            self.parent.as_deref(),
                            NoticeLevel::Warning,
                            NoticeCode::Other,
                            text,
                        )
                        .await;
                    return LoopEnd {
                        final_text,
                        ..LoopEnd::new(StopReason::Other)
                    };
                }
                _ => {}
            }
            if has_calls {
                let mut blocks = self.run_calls(&turn, &items, &tools).await;
                blocks.extend(self.take_steer());
                self.append(Message::user(blocks)).await;
                if self.cancel.is_cancelled() {
                    return LoopEnd::new(StopReason::Interrupted);
                }
                continue;
            }
            let steer = self.take_steer_or_close();
            if !steer.is_empty() {
                self.append(Message::user(steer)).await;
                continue;
            }
            return LoopEnd {
                final_text,
                ..LoopEnd::new(StopReason::EndTurn)
            };
        }
    }

    /// Completes the items of calls that are answered without running.
    async fn answer_unrun(&self, items: &CallItems) {
        for id in items.values() {
            let _ = self
                .core
                .emitter
                .complete_item(id, ItemStatus::Cancelled)
                .await;
        }
    }

    /// Streams one request, retrying failures that may pass.
    async fn call_model(&mut self, mut req: ModelRequest, tools: &ToolSet) -> ModelOutcome {
        let resolved = match self.core.resolve_model(&self.model) {
            Ok(r) => r,
            Err(e) => return ModelOutcome::End(LoopEnd::error(e.to_string())),
        };
        req.model = resolved.model.clone();
        let backoff = ac_llm::Backoff::default();
        let mut attempt = 0u32;
        loop {
            let started = tokio::select! {
                biased;
                () = self.cancel.cancelled() => return ModelOutcome::End(LoopEnd::new(StopReason::Interrupted)),
                r = resolved.provider.stream(req.clone()) => r,
            };
            let error = match started {
                Ok(stream) => {
                    let mut streamer = Streamer::new(&self.core, self.parent.as_deref(), tools);
                    let end = streamer.run(stream, &self.cancel).await;
                    match end {
                        StreamEnd::Done(turn) => {
                            let turn = *turn;
                            self.record_usage(&resolved.model, &turn).await;
                            return ModelOutcome::Turn(Box::new(turn), streamer.calls);
                        }
                        StreamEnd::Interrupted => {
                            return ModelOutcome::End(LoopEnd::new(StopReason::Interrupted));
                        }
                        StreamEnd::Failed { error, emitted } if emitted => {
                            return ModelOutcome::End(LoopEnd::error(error.to_string()));
                        }
                        StreamEnd::Failed { error, .. } => error,
                    }
                }
                Err(e) => e,
            };
            if matches!(error, LlmError::ContextTooLong(_)) {
                return ModelOutcome::TooLong;
            }
            let delay = backoff.delay_for(&error, attempt, jitter());
            let Some(delay) = delay.filter(|_| attempt < MAX_RETRIES) else {
                return ModelOutcome::End(LoopEnd::error(error.to_string()));
            };
            attempt += 1;
            let text = format!(
                "The model request failed ({error}); retrying in {:.1} s (attempt {attempt} of {MAX_RETRIES}).",
                delay.as_secs_f64()
            );
            self.core
                .notice(
                    self.parent.as_deref(),
                    NoticeLevel::Warning,
                    NoticeCode::Retry,
                    text,
                )
                .await;
            tokio::select! {
                () = self.cancel.cancelled() => return ModelOutcome::End(LoopEnd::new(StopReason::Interrupted)),
                () = tokio::time::sleep(delay) => {}
            }
        }
    }

    /// Adds a request's usage to the turn and reports the running total.
    pub async fn record_usage(&self, requested: &str, turn: &AssistantTurn) {
        let provider = self.model.split('/').next().unwrap_or_default();
        let served = turn.model.as_deref().unwrap_or(requested);
        let model_id = format!("{provider}/{served}");
        let cost = self.core.driver.cost(&model_id, &turn.usage);
        let context = if self.parent.is_none() {
            self.core.driver.limits(&self.model).0
        } else {
            None
        };
        let report = {
            let mut u = lock(&self.usage);
            u.add_request(&model_id, &turn.usage, cost, context);
            u.report()
        };
        let _ = self.core.emitter.usage(report).await;
    }

    /// Completes the loop's plan item, if it has one.
    pub async fn finish(&self) {
        if let Some(id) = self.plan_item.lock().await.take() {
            let _ = self
                .core
                .emitter
                .complete_item(&id, ItemStatus::Completed)
                .await;
        }
    }
}
