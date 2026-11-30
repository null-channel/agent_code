//! Parses the Responses API streaming events (`response.created`,
//! `response.output_item.added` / `.done`, `response.output_text.delta`,
//! `response.refusal.delta`, `response.reasoning_summary_text.delta`,
//! `response.function_call_arguments.delta`, `response.completed`,
//! `response.incomplete`, `response.failed`, `error`).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::error::LlmError;
use crate::events::{AssistantTurn, StopReason, StreamEvent, ToolCall, Usage, parse_tool_input};
use crate::http::{EventParser, stream_error};
use crate::sse::SseEvent;
use crate::types::{ContentBlock, Dialect, Message, NativeContent, OpaqueReasoning, Role};

#[derive(Deserialize)]
struct ItemDone {
    output_index: u64,
    item: Box<RawValue>,
}

#[derive(Default)]
pub(crate) struct Parser {
    started: bool,
    model: Option<String>,
    /// output_index -> call_id for function calls in progress.
    calls: BTreeMap<u64, String>,
    /// Completed output items, by output_index, exactly as received.
    items: BTreeMap<u64, Box<RawValue>>,
    refusal: String,
    usage: Usage,
}

pub(crate) fn parse_usage(u: &Value) -> Usage {
    let n = |p: &str| u.pointer(p).and_then(Value::as_u64);
    let cached = n("/input_tokens_details/cached_tokens");
    let written = n("/input_tokens_details/cache_write_tokens");
    Usage {
        // `input_tokens` includes cached reads and cache writes; report the
        // uncached remainder.
        input_tokens: n("/input_tokens").map(|t| {
            t.saturating_sub(cached.unwrap_or(0))
                .saturating_sub(written.unwrap_or(0))
        }),
        output_tokens: n("/output_tokens"),
        cache_read_tokens: cached,
        cache_write_tokens: written,
        cache_write_long_tokens: n(
            "/input_tokens_details/cache_write_tokens_details/ttl_12h_tokens",
        ),
        reasoning_tokens: n("/output_tokens_details/reasoning_tokens"),
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_owned()
}

impl Parser {
    fn start(&mut self, data: &Value, out: &mut Vec<StreamEvent>) {
        if let Some(m) = data.pointer("/response/model").and_then(Value::as_str) {
            self.model = Some(m.to_owned());
        }
        if !self.started {
            self.started = true;
            out.push(StreamEvent::Start {
                model: self.model.clone(),
            });
        }
    }

    fn item_done(&mut self, ev: &str, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let done: ItemDone = serde_json::from_str(ev)
            .map_err(|e| LlmError::Protocol(format!("bad output_item.done event: {e}")))?;
        let item: Value = serde_json::from_str(done.item.get())
            .map_err(|e| LlmError::Protocol(format!("bad output item: {e}")))?;
        if s(&item, "type") == "function_call" {
            out.push(StreamEvent::ToolCallEnd {
                call: ToolCall {
                    id: s(&item, "call_id"),
                    name: s(&item, "name"),
                    input: parse_tool_input(&s(&item, "arguments")),
                },
            });
        }
        self.items.insert(done.output_index, done.item);
        Ok(())
    }

    fn finish(&mut self, response: &Value) -> Result<AssistantTurn, LlmError> {
        if let Some(u) = response.get("usage").filter(|u| !u.is_null()) {
            self.usage.merge(&parse_usage(u));
        }
        if let Some(m) = response.get("model").and_then(Value::as_str) {
            self.model = Some(m.to_owned());
        }
        let mut content = Vec::new();
        let mut tool_calls = Vec::new();
        let mut refusal = std::mem::take(&mut self.refusal);
        let items: Vec<Box<RawValue>> = std::mem::take(&mut self.items).into_values().collect();
        for raw in &items {
            let item: Value = serde_json::from_str(raw.get())
                .map_err(|e| LlmError::Protocol(format!("bad output item: {e}")))?;
            match s(&item, "type").as_str() {
                "message" => {
                    for part in item
                        .get("content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        match s(part, "type").as_str() {
                            "output_text" => content.push(ContentBlock::Text {
                                text: s(part, "text"),
                            }),
                            "refusal" if refusal.is_empty() => refusal = s(part, "refusal"),
                            _ => {}
                        }
                    }
                }
                "reasoning" => {
                    let texts: Vec<String> = item
                        .get("summary")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .chain(
                            item.get("content")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten(),
                        )
                        .map(|p| s(p, "text"))
                        .filter(|t| !t.is_empty())
                        .collect();
                    content.push(ContentBlock::Reasoning {
                        text: texts.join("\n\n"),
                        opaque: Some(OpaqueReasoning {
                            dialect: Dialect::OpenAiResponses,
                            payload: raw.clone(),
                        }),
                    });
                }
                "function_call" => {
                    let parsed = parse_tool_input(&s(&item, "arguments"));
                    content.push(ContentBlock::ToolCall {
                        id: s(&item, "call_id"),
                        name: s(&item, "name"),
                        input: parsed
                            .clone()
                            .unwrap_or_else(|_| Value::Object(serde_json::Map::new())),
                    });
                    tool_calls.push(ToolCall {
                        id: s(&item, "call_id"),
                        name: s(&item, "name"),
                        input: parsed,
                    });
                }
                _ => {}
            }
        }
        let status = s(response, "status");
        let reason = response
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        let stop_reason = match (status.as_str(), reason) {
            ("incomplete", "max_output_tokens") => StopReason::MaxTokens,
            ("incomplete", "content_filter") => StopReason::Refusal {
                category: Some("content_filter".to_owned()),
                explanation: (!refusal.is_empty()).then_some(refusal),
            },
            ("incomplete", r) => StopReason::Other(if r.is_empty() {
                "incomplete".to_owned()
            } else {
                r.to_owned()
            }),
            _ if !tool_calls.is_empty() => StopReason::ToolUse,
            _ if !refusal.is_empty() => StopReason::Refusal {
                category: None,
                explanation: Some(refusal),
            },
            _ => StopReason::EndTurn,
        };
        Ok(AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
                native: Some(NativeContent {
                    dialect: Dialect::OpenAiResponses,
                    items,
                }),
            },
            stop_reason,
            usage: self.usage,
            model: self.model.clone(),
            tool_calls,
        })
    }
}

impl EventParser for Parser {
    fn on_event(&mut self, ev: SseEvent, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let data: Value = serde_json::from_str(&ev.data)
            .map_err(|e| LlmError::Protocol(format!("event data is not JSON: {e}")))?;
        let kind = data
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(ev.event)
            .unwrap_or_default();
        match kind.as_str() {
            "response.created" | "response.in_progress" | "response.queued" => {
                self.start(&data, out)
            }
            "response.output_item.added" => {
                let item = data.get("item").cloned().unwrap_or(Value::Null);
                if s(&item, "type") == "function_call" {
                    let idx = data
                        .get("output_index")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let id = s(&item, "call_id");
                    self.calls.insert(idx, id.clone());
                    out.push(StreamEvent::ToolCallStart {
                        id,
                        name: s(&item, "name"),
                    });
                }
            }
            "response.output_text.delta" => out.push(StreamEvent::TextDelta {
                text: s(&data, "delta"),
            }),
            "response.refusal.delta" => self.refusal.push_str(&s(&data, "delta")),
            "response.reasoning_summary_part.added" => {
                if data
                    .get("summary_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    > 0
                {
                    out.push(StreamEvent::ReasoningDelta {
                        text: "\n\n".to_owned(),
                    });
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                out.push(StreamEvent::ReasoningDelta {
                    text: s(&data, "delta"),
                })
            }
            "response.function_call_arguments.delta" => {
                let idx = data
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let id = self.calls.get(&idx).cloned().unwrap_or_default();
                out.push(StreamEvent::ToolCallDelta {
                    id,
                    json: s(&data, "delta"),
                });
            }
            "response.output_item.done" => self.item_done(&ev.data, out)?,
            "response.completed" | "response.incomplete" => {
                let resp = data.get("response").cloned().unwrap_or(Value::Null);
                let turn = self.finish(&resp)?;
                out.push(StreamEvent::Usage { usage: turn.usage });
                out.push(StreamEvent::Done { turn });
            }
            "response.failed" => {
                let e = data
                    .pointer("/response/error")
                    .cloned()
                    .unwrap_or(Value::Null);
                let code = e.get("code").and_then(Value::as_str);
                return Err(stream_error(None, code, &s(&e, "message")));
            }
            "error" => {
                let code = data.get("code").and_then(Value::as_str);
                return Err(stream_error(None, code, &s(&data, "message")));
            }
            other => tracing::trace!(event = other, "ignoring stream event"),
        }
        Ok(())
    }

    fn on_eof(&mut self, _out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        Err(LlmError::Network(
            "the stream ended before response.completed".to_owned(),
        ))
    }
}
