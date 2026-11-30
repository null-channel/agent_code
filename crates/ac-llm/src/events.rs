//! What a model stream yields.

use std::pin::Pin;
use std::task::{Context, Poll};

use futures::Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::LlmError;
use crate::types::{ContentBlock, Message, ToolResultContent};

/// Token counts. Each field is `None` when the provider did not report it.
///
/// `input_tokens` counts uncached input only; total prompt size is
/// `input_tokens + cache_read_tokens + cache_write_tokens`. Providers that
/// report an inclusive input count are normalised to this.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    /// All tokens written to the prompt cache.
    pub cache_write_tokens: Option<u64>,
    /// The part of `cache_write_tokens` written with the provider's longer
    /// cache lifetime (Anthropic 1 hour, OpenAI 12 hours), when reported.
    pub cache_write_long_tokens: Option<u64>,
    /// Reasoning tokens; already included in `output_tokens`.
    pub reasoning_tokens: Option<u64>,
}

impl Usage {
    /// Overwrite fields that `newer` reports, keeping the rest.
    pub fn merge(&mut self, newer: &Usage) {
        fn take(dst: &mut Option<u64>, src: Option<u64>) {
            if src.is_some() {
                *dst = src;
            }
        }
        take(&mut self.input_tokens, newer.input_tokens);
        take(&mut self.output_tokens, newer.output_tokens);
        take(&mut self.cache_read_tokens, newer.cache_read_tokens);
        take(&mut self.cache_write_tokens, newer.cache_write_tokens);
        take(
            &mut self.cache_write_long_tokens,
            newer.cache_write_long_tokens,
        );
        take(&mut self.reasoning_tokens, newer.reasoning_tokens);
    }

    /// Total prompt tokens (uncached + cache read + cache write), if the
    /// uncached count is known.
    pub fn total_input_tokens(&self) -> Option<u64> {
        Some(
            self.input_tokens?
                + self.cache_read_tokens.unwrap_or(0)
                + self.cache_write_tokens.unwrap_or(0),
        )
    }
}

/// Why the model stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StopReason {
    /// The model finished its turn.
    EndTurn,
    /// The model wants tool results before continuing.
    ToolUse,
    /// The output limit was reached. Tool input in this turn may be cut off.
    MaxTokens,
    /// The context window filled up during generation.
    ContextWindowExceeded,
    /// The provider or its safety system declined. Never run this turn's
    /// tools: a refusal can cut a tool call off mid-input.
    Refusal {
        category: Option<String>,
        explanation: Option<String>,
    },
    /// The provider paused a long turn. Append the assistant message as it
    /// is and send the request again (no extra user message) to continue.
    PauseTurn,
    /// Any other reason, with the provider's own name for it.
    Other(String),
}

/// Tool input that could not be parsed as JSON. The loop turns this into an
/// error tool result instead of running the tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("tool input is not valid JSON: {message}")]
pub struct ToolInputProblem {
    /// The accumulated input text as received.
    pub raw: String,
    /// The parser's message.
    pub message: String,
}

impl ToolInputProblem {
    /// An error tool result telling the model its input was invalid, in the
    /// shape `{"INVALID_JSON": "<raw input>"}`.
    pub fn error_result(&self, call_id: &str) -> ContentBlock {
        let mut map = serde_json::Map::new();
        map.insert("INVALID_JSON".to_owned(), Value::String(self.raw.clone()));
        ContentBlock::ToolResult {
            call_id: call_id.to_owned(),
            content: vec![ToolResultContent::Text {
                text: Value::Object(map).to_string(),
            }],
            is_error: true,
        }
    }
}

/// Parse accumulated tool-input JSON. Empty input means `{}`.
pub fn parse_tool_input(raw: &str) -> Result<Value, ToolInputProblem> {
    if raw.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str::<Value>(raw).map_err(|e| ToolInputProblem {
        raw: raw.to_owned(),
        message: e.to_string(),
    })
}

/// A completed tool call. `input` is the parsed value, or the problem when
/// the JSON was malformed. Schema validation is the tool layer's job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Result<Value, ToolInputProblem>,
}

/// The end of a successful stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantTurn {
    /// The assistant message, exactly as it must be appended to history.
    pub message: Message,
    pub stop_reason: StopReason,
    pub usage: Usage,
    /// The model that produced the message, when the provider names it. It
    /// can differ from the requested model (for example after a fallback).
    pub model: Option<String>,
    /// The tool calls to run, in order, taken from `message`. A call whose
    /// input was malformed carries the problem; the replayed message then
    /// holds `{}` as that call's input.
    pub tool_calls: Vec<ToolCall>,
}

/// One event from a model stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    /// The provider accepted the request. `model` is the serving model.
    Start {
        model: Option<String>,
    },
    TextDelta {
        text: String,
    },
    /// Reasoning summary text.
    ReasoningDelta {
        text: String,
    },
    ToolCallStart {
        id: String,
        name: String,
    },
    /// A fragment of the tool input JSON.
    ToolCallDelta {
        id: String,
        json: String,
    },
    /// The call's input is complete. Informational: run the calls listed in
    /// [`AssistantTurn::tool_calls`], which reflect the final message.
    ToolCallEnd {
        call: ToolCall,
    },
    /// The provider switched models mid-request (server-side fallback).
    ModelSwitched {
        from: Option<String>,
        to: Option<String>,
    },
    /// Cumulative usage so far.
    Usage {
        usage: Usage,
    },
    /// Always the last event of a successful stream.
    Done {
        turn: AssistantTurn,
    },
}

type Inner = Pin<Box<dyn Stream<Item = Result<StreamEvent, LlmError>> + Send>>;

/// A stream of [`StreamEvent`]s ending in [`StreamEvent::Done`], or in an
/// error. Dropping it aborts the underlying HTTP request.
pub struct ModelStream {
    inner: Inner,
}

impl ModelStream {
    pub fn new(inner: impl Stream<Item = Result<StreamEvent, LlmError>> + Send + 'static) -> Self {
        Self {
            inner: Box::pin(inner),
        }
    }

    /// Drain the stream and return the final turn.
    pub async fn final_turn(mut self) -> Result<AssistantTurn, LlmError> {
        use futures::StreamExt;
        while let Some(ev) = self.next().await {
            if let StreamEvent::Done { turn } = ev? {
                return Ok(turn);
            }
        }
        Err(LlmError::Protocol(
            "stream ended without a final message".to_owned(),
        ))
    }
}

impl std::fmt::Debug for ModelStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ModelStream")
    }
}

impl Stream for ModelStream {
    type Item = Result<StreamEvent, LlmError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}
