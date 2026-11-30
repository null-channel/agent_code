//! Parses the Messages API SSE stream (`message_start`,
//! `content_block_start` / `_delta` / `_stop`, `message_delta`,
//! `message_stop`, `ping`, `error`) into stream events, and assembles the
//! assistant message to append to history.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::error::LlmError;
use crate::events::{
    AssistantTurn, StopReason, StreamEvent, ToolCall, ToolInputProblem, Usage, parse_tool_input,
};
use crate::http::{EventParser, stream_error};
use crate::sse::SseEvent;
use crate::types::{ContentBlock, Dialect, Message, NativeContent, OpaqueReasoning, Role};

struct Block {
    raw: Map<String, Value>,
    json: Option<String>,
    problem: Option<ToolInputProblem>,
}

impl Block {
    fn kind(&self) -> &str {
        self.raw.get("type").and_then(Value::as_str).unwrap_or("")
    }
    fn str_field(&self, k: &str) -> String {
        self.raw
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }
    fn append(&mut self, k: &str, s: &str) {
        let cur = self.str_field(k);
        self.raw.insert(k.to_owned(), Value::String(cur + s));
    }
}

#[derive(Default)]
pub(crate) struct Parser {
    model: Option<String>,
    blocks: BTreeMap<u64, Block>,
    usage: Usage,
    stop_reason: Option<String>,
    stop_details: Option<Value>,
}

pub(crate) fn parse_usage(u: &Value) -> Usage {
    let n = |v: Option<&Value>| v.and_then(Value::as_u64);
    Usage {
        input_tokens: n(u.get("input_tokens")),
        output_tokens: n(u.get("output_tokens")),
        cache_read_tokens: n(u.get("cache_read_input_tokens")),
        cache_write_tokens: n(u.get("cache_creation_input_tokens")),
        cache_write_long_tokens: n(u.pointer("/cache_creation/ephemeral_1h_input_tokens")),
        reasoning_tokens: n(u.pointer("/output_tokens_details/thinking_tokens")),
    }
}

fn protocol(what: &str) -> LlmError {
    LlmError::Protocol(format!("unexpected Messages API event: {what}"))
}

impl Parser {
    fn block(&mut self, data: &Value) -> Result<(u64, &mut Block), LlmError> {
        let idx = data
            .get("index")
            .and_then(Value::as_u64)
            .ok_or_else(|| protocol("missing index"))?;
        let b = self
            .blocks
            .get_mut(&idx)
            .ok_or_else(|| protocol("delta for a block that was not started"))?;
        Ok((idx, b))
    }

    fn start(&mut self, data: &Value, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let idx = data
            .get("index")
            .and_then(Value::as_u64)
            .ok_or_else(|| protocol("missing index"))?;
        let raw = data
            .get("content_block")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| protocol("content_block_start without content_block"))?;
        let b = Block {
            raw,
            json: None,
            problem: None,
        };
        match b.kind() {
            "tool_use" => out.push(StreamEvent::ToolCallStart {
                id: b.str_field("id"),
                name: b.str_field("name"),
            }),
            "text" if !b.str_field("text").is_empty() => out.push(StreamEvent::TextDelta {
                text: b.str_field("text"),
            }),
            "thinking" if !b.str_field("thinking").is_empty() => {
                out.push(StreamEvent::ReasoningDelta {
                    text: b.str_field("thinking"),
                })
            }
            "fallback" => {
                let m = |k: &str| {
                    b.raw
                        .get(k)
                        .and_then(|v| v.get("model"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                };
                out.push(StreamEvent::ModelSwitched {
                    from: m("from"),
                    to: m("to"),
                });
            }
            _ => {}
        }
        self.blocks.insert(idx, b);
        Ok(())
    }

    fn delta(&mut self, data: &Value, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let d = data.get("delta").cloned().unwrap_or(Value::Null);
        let (_, b) = self.block(data)?;
        let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        match d.get("type").and_then(Value::as_str).unwrap_or("") {
            "text_delta" => {
                let t = s("text");
                b.append("text", &t);
                out.push(StreamEvent::TextDelta { text: t });
            }
            "thinking_delta" => {
                let t = s("thinking");
                b.append("thinking", &t);
                if !t.is_empty() {
                    out.push(StreamEvent::ReasoningDelta { text: t });
                }
            }
            "signature_delta" => b.append("signature", &s("signature")),
            "input_json_delta" => {
                let frag = s("partial_json");
                b.json.get_or_insert_with(String::new).push_str(&frag);
                if b.kind() == "tool_use" && !frag.is_empty() {
                    out.push(StreamEvent::ToolCallDelta {
                        id: b.str_field("id"),
                        json: frag,
                    });
                }
            }
            "citations_delta" => {
                if let Some(c) = d.get("citation") {
                    let arr = b
                        .raw
                        .entry("citations")
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if !arr.is_array() {
                        *arr = Value::Array(Vec::new());
                    }
                    if let Some(a) = arr.as_array_mut() {
                        a.push(c.clone());
                    }
                }
            }
            other => tracing::debug!(delta = other, "ignoring unknown content delta"),
        }
        Ok(())
    }

    fn stop(&mut self, data: &Value, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let (_, b) = self.block(data)?;
        let is_tool = b.kind() == "tool_use";
        if is_tool || b.json.is_some() {
            let text = b.json.take().unwrap_or_default();
            let parsed = parse_tool_input(&text);
            let input = match &parsed {
                Ok(v) => v.clone(),
                // The replayed block needs an object; the problem goes to the
                // loop, which answers with an error tool result.
                Err(_) => Value::Object(Map::new()),
            };
            b.raw.insert("input".to_owned(), input);
            if let Err(p) = &parsed {
                b.problem = Some(p.clone());
            }
            if is_tool {
                out.push(StreamEvent::ToolCallEnd {
                    call: ToolCall {
                        id: b.str_field("id"),
                        name: b.str_field("name"),
                        input: parsed,
                    },
                });
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<AssistantTurn, LlmError> {
        let blocks: Vec<Block> = std::mem::take(&mut self.blocks).into_values().collect();
        let kept = replay_filter(&blocks);
        let mut items = Vec::new();
        let mut content = Vec::new();
        let mut tool_calls = Vec::new();
        for b in kept {
            let value = Value::Object(b.raw.clone());
            let raw = serde_json::value::to_raw_value(&value)
                .map_err(|e| LlmError::Protocol(format!("could not encode block: {e}")))?;
            match b.kind() {
                "text" => content.push(ContentBlock::Text {
                    text: b.str_field("text"),
                }),
                "thinking" | "redacted_thinking" => content.push(ContentBlock::Reasoning {
                    text: b.str_field("thinking"),
                    opaque: Some(OpaqueReasoning {
                        dialect: Dialect::AnthropicMessages,
                        payload: raw.clone(),
                    }),
                }),
                "tool_use" => {
                    let input = b.raw.get("input").cloned().unwrap_or(Value::Null);
                    content.push(ContentBlock::ToolCall {
                        id: b.str_field("id"),
                        name: b.str_field("name"),
                        input: input.clone(),
                    });
                    tool_calls.push(ToolCall {
                        id: b.str_field("id"),
                        name: b.str_field("name"),
                        input: match &b.problem {
                            Some(p) => Err(p.clone()),
                            None => Ok(input),
                        },
                    });
                }
                _ => {}
            }
            items.push(raw);
        }
        let stop_reason = match self.stop_reason.as_deref() {
            Some("end_turn") => StopReason::EndTurn,
            Some("tool_use") => StopReason::ToolUse,
            Some("max_tokens") => StopReason::MaxTokens,
            Some("pause_turn") => StopReason::PauseTurn,
            Some("model_context_window_exceeded") => StopReason::ContextWindowExceeded,
            Some("refusal") => {
                let d = self.stop_details.as_ref();
                let s = |k: &str| {
                    d.and_then(|d| d.get(k))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                };
                StopReason::Refusal {
                    category: s("category"),
                    explanation: s("explanation"),
                }
            }
            Some(other) => StopReason::Other(other.to_owned()),
            None => StopReason::Other("unknown".to_owned()),
        };
        Ok(AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
                native: Some(NativeContent {
                    dialect: Dialect::AnthropicMessages,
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

/// After a mid-output server-side fallback, the reference says to omit
/// `thinking`, `redacted_thinking`, `tool_use`, unpaired `server_tool_use`
/// and unrecognised blocks that appear before the final `fallback` block,
/// and to keep the `fallback` block where it appeared. Everything else is
/// replayed unchanged.
fn replay_filter(blocks: &[Block]) -> Vec<&Block> {
    let boundary = blocks.iter().rposition(|b| b.kind() == "fallback");
    let Some(boundary) = boundary else {
        return blocks.iter().collect();
    };
    let result_ids: Vec<String> = blocks[..boundary]
        .iter()
        .filter(|b| b.kind().ends_with("_tool_result"))
        .map(|b| b.str_field("tool_use_id"))
        .collect();
    blocks
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            if *i >= boundary {
                return true;
            }
            match b.kind() {
                "text" | "fallback" => true,
                "server_tool_use" => result_ids.contains(&b.str_field("id")),
                k if k.ends_with("_tool_result") => true,
                _ => false,
            }
        })
        .map(|(_, b)| b)
        .collect()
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
            "message_start" => {
                let msg = data.get("message").cloned().unwrap_or(Value::Null);
                self.model = msg.get("model").and_then(Value::as_str).map(str::to_owned);
                out.push(StreamEvent::Start {
                    model: self.model.clone(),
                });
                if let Some(u) = msg.get("usage") {
                    self.usage.merge(&parse_usage(u));
                    out.push(StreamEvent::Usage { usage: self.usage });
                }
            }
            "content_block_start" => self.start(&data, out)?,
            "content_block_delta" => self.delta(&data, out)?,
            "content_block_stop" => self.stop(&data, out)?,
            "message_delta" => {
                let d = data.get("delta");
                if let Some(r) = d.and_then(|d| d.get("stop_reason")).and_then(Value::as_str) {
                    self.stop_reason = Some(r.to_owned());
                }
                let details = d
                    .and_then(|d| d.get("stop_details"))
                    .or_else(|| data.get("stop_details"))
                    .filter(|v| !v.is_null());
                if let Some(sd) = details {
                    self.stop_details = Some(sd.clone());
                }
                if let Some(u) = data.get("usage") {
                    self.usage.merge(&parse_usage(u));
                    out.push(StreamEvent::Usage { usage: self.usage });
                }
            }
            "message_stop" => {
                let turn = self.finish()?;
                out.push(StreamEvent::Done { turn });
            }
            "ping" => {}
            "error" => {
                let e = data.get("error");
                let s = |k: &str| e.and_then(|e| e.get(k)).and_then(Value::as_str);
                return Err(stream_error(s("type"), None, s("message").unwrap_or("")));
            }
            other => tracing::debug!(event = other, "ignoring unknown stream event"),
        }
        Ok(())
    }

    fn on_eof(&mut self, _out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        Err(LlmError::Network(
            "the stream ended before message_stop".to_owned(),
        ))
    }
}
