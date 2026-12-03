//! Consumes one model stream and emits items as it goes: an `agent_message`
//! for text, a `reasoning` item (summarised) for reasoning text, and a
//! `tool_call` item per call. Text and reasoning items complete when the
//! stream moves on to something else or ends; tool call items stay open
//! until the call has run.

use std::collections::HashMap;

use ac_llm::{AssistantTurn, LlmError, ModelStream, StreamEvent};
use ac_protocol::driver::DriverItem;
use ac_protocol::model::{
    AgentMessageItem, DeltaChannel, ItemBody, ItemPatch, ItemStatus, NoticeCode, NoticeLevel,
    ReasoningItem, ToolCallItem, ToolInfo, ToolKind,
};
use futures::StreamExt as _;
use tokio_util::sync::CancellationToken;

use crate::core::Core;
use crate::toolset::ToolSet;

/// How a stream ended.
pub(crate) enum StreamEnd {
    /// The final message.
    Done(Box<AssistantTurn>),
    /// Interrupted; open items were completed as cancelled.
    Interrupted,
    /// The stream failed; open items were completed as failed. `emitted`
    /// says whether anything reached the person (then it is not retried).
    Failed { error: LlmError, emitted: bool },
}

/// The items of one stream.
pub(crate) struct Streamer<'a> {
    core: &'a Core,
    parent: Option<&'a str>,
    tools: &'a ToolSet,
    text: Option<String>,
    reasoning: Option<String>,
    /// Tool call id to item id.
    pub calls: HashMap<String, String>,
    emitted: bool,
}

impl<'a> Streamer<'a> {
    pub fn new(core: &'a Core, parent: Option<&'a str>, tools: &'a ToolSet) -> Self {
        Self {
            core,
            parent,
            tools,
            text: None,
            reasoning: None,
            calls: HashMap::new(),
            emitted: false,
        }
    }

    fn item(&self, id: String, body: ItemBody) -> DriverItem {
        DriverItem {
            id,
            parent_id: self.parent.map(str::to_owned),
            status: ItemStatus::InProgress,
            body,
        }
    }

    async fn close_text(&mut self, status: ItemStatus) {
        if let Some(id) = self.text.take() {
            let _ = self.core.emitter.complete_item(&id, status).await;
        }
    }

    async fn close_reasoning(&mut self, status: ItemStatus) {
        if let Some(id) = self.reasoning.take() {
            let _ = self.core.emitter.complete_item(&id, status).await;
        }
    }

    /// Starts the tool call item for a call, unless it already exists.
    pub async fn start_call(&mut self, call_id: &str, model_name: &str) -> String {
        if let Some(id) = self.calls.get(call_id) {
            return id.clone();
        }
        let id = self.core.next_id();
        let (name, kind) = match self.tools.by_model(model_name) {
            Some(t) => (t.spec.name.clone(), t.spec.kind.clone()),
            None => (self.tools.internal_name(model_name), ToolKind::Other),
        };
        let body = ItemBody::ToolCall(ToolCallItem {
            tool: ToolInfo {
                name,
                kind,
                title: None,
            },
            input: None,
            content: Vec::new(),
            locations: Vec::new(),
        });
        let _ = self
            .core
            .emitter
            .item_started(self.item(id.clone(), body))
            .await;
        self.calls.insert(call_id.to_owned(), id.clone());
        self.emitted = true;
        id
    }

    /// Gives a call's item its input and title.
    pub async fn describe_call(&self, item_id: &str, input: &serde_json::Value) {
        let Some(item) = self.core.emitter.item(item_id).await else {
            return;
        };
        let ItemBody::ToolCall(mut body) = item.body else {
            return;
        };
        if body.input.as_ref() == Some(input) {
            return;
        }
        body.input = Some(input.clone());
        body.tool.title = self.core.tools.title(&body.tool.name, input);
        let patch = ItemPatch {
            status: None,
            body: Some(ItemBody::ToolCall(body)),
        };
        let _ = self.core.emitter.item_updated(item_id, patch).await;
    }

    async fn on_event(&mut self, ev: StreamEvent) -> Option<AssistantTurn> {
        match ev {
            StreamEvent::TextDelta { text } => {
                self.close_reasoning(ItemStatus::Completed).await;
                if self.text.is_none() {
                    let id = self.core.next_id();
                    let body = ItemBody::AgentMessage(AgentMessageItem {
                        text: String::new(),
                    });
                    let _ = self
                        .core
                        .emitter
                        .item_started(self.item(id.clone(), body))
                        .await;
                    self.text = Some(id);
                }
                if let Some(id) = &self.text {
                    let _ = self
                        .core
                        .emitter
                        .item_delta(id, DeltaChannel::Text, &text)
                        .await;
                }
                self.emitted = true;
            }
            StreamEvent::ReasoningDelta { text } => {
                if text.is_empty() {
                    return None;
                }
                self.close_text(ItemStatus::Completed).await;
                if self.reasoning.is_none() {
                    let id = self.core.next_id();
                    let body = ItemBody::Reasoning(ReasoningItem {
                        text: String::new(),
                        summarized: true,
                    });
                    let _ = self
                        .core
                        .emitter
                        .item_started(self.item(id.clone(), body))
                        .await;
                    self.reasoning = Some(id);
                }
                if let Some(id) = &self.reasoning {
                    let _ = self
                        .core
                        .emitter
                        .item_delta(id, DeltaChannel::Text, &text)
                        .await;
                }
                self.emitted = true;
            }
            StreamEvent::ToolCallStart { id, name } => {
                self.close_text(ItemStatus::Completed).await;
                self.close_reasoning(ItemStatus::Completed).await;
                self.start_call(&id, &name).await;
            }
            StreamEvent::ToolCallEnd { call } => {
                let item = self.start_call(&call.id, &call.name).await;
                if let Ok(input) = &call.input {
                    self.describe_call(&item, input).await;
                }
            }
            StreamEvent::ModelSwitched { from, to } => {
                let text = format!(
                    "The provider switched from {} to {}.",
                    from.as_deref().unwrap_or("the requested model"),
                    to.as_deref().unwrap_or("another model")
                );
                self.core
                    .notice(
                        self.parent,
                        NoticeLevel::Info,
                        NoticeCode::ModelRerouted,
                        text,
                    )
                    .await;
            }
            StreamEvent::Done { turn } => return Some(turn),
            StreamEvent::Start { .. }
            | StreamEvent::ToolCallDelta { .. }
            | StreamEvent::Usage { .. } => {}
        }
        None
    }

    /// Reads the stream to its end, or until `cancel` fires.
    pub async fn run(&mut self, mut stream: ModelStream, cancel: &CancellationToken) -> StreamEnd {
        loop {
            let next = tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    self.abort(ItemStatus::Cancelled).await;
                    return StreamEnd::Interrupted;
                }
                n = stream.next() => n,
            };
            match next {
                Some(Ok(ev)) => {
                    if let Some(turn) = self.on_event(ev).await {
                        self.close_text(ItemStatus::Completed).await;
                        self.close_reasoning(ItemStatus::Completed).await;
                        for call in &turn.tool_calls {
                            let item = self.start_call(&call.id, &call.name).await;
                            if let Ok(input) = &call.input {
                                self.describe_call(&item, input).await;
                            }
                        }
                        return StreamEnd::Done(Box::new(turn));
                    }
                }
                Some(Err(error)) => {
                    self.abort(ItemStatus::Failed).await;
                    return StreamEnd::Failed {
                        error,
                        emitted: self.emitted,
                    };
                }
                None => {
                    self.abort(ItemStatus::Failed).await;
                    return StreamEnd::Failed {
                        error: LlmError::Protocol(
                            "the stream ended without a final message".into(),
                        ),
                        emitted: self.emitted,
                    };
                }
            }
        }
    }

    /// Completes every open item of this stream with `status`.
    pub async fn abort(&mut self, status: ItemStatus) {
        self.close_text(status.clone()).await;
        self.close_reasoning(status.clone()).await;
        for (_, id) in self.calls.drain() {
            if self.core.emitter.item(&id).await.is_some() {
                let _ = self.core.emitter.complete_item(&id, status.clone()).await;
            }
        }
    }
}
