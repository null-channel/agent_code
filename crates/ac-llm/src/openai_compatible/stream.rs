//! Parses `chat.completion.chunk` streams. Tolerant of the variations
//! compatible servers have: usage missing, in every chunk, or only in the
//! final chunk; tool-call arguments in fragments or in one piece; tool
//! calls without ids; a missing `[DONE]`; `reasoning_content` or
//! `reasoning` deltas.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::LlmError;
use crate::events::{AssistantTurn, StopReason, StreamEvent, ToolCall, Usage, parse_tool_input};
use crate::http::{EventParser, stream_error};
use crate::sse::SseEvent;
use crate::types::{ContentBlock, Dialect, Message, NativeContent, Role};

use super::request::assistant_value;

struct Call {
    id: String,
    name: String,
    args: String,
}

#[derive(Default)]
pub(crate) struct Parser {
    redact_errors: bool,
    started: bool,
    model: Option<String>,
    text: String,
    reasoning: String,
    refusal: String,
    calls: BTreeMap<u64, Call>,
    finish_reason: Option<String>,
    usage: Usage,
}

pub(crate) fn parse_usage(u: &Value) -> Usage {
    let n = |p: &str| u.pointer(p).and_then(Value::as_u64);
    let cached = n("/prompt_tokens_details/cached_tokens");
    let written = n("/prompt_tokens_details/cache_write_tokens");
    Usage {
        input_tokens: n("/prompt_tokens").map(|t| {
            t.saturating_sub(cached.unwrap_or(0))
                .saturating_sub(written.unwrap_or(0))
        }),
        output_tokens: n("/completion_tokens"),
        cache_read_tokens: cached,
        cache_write_tokens: written,
        cache_write_long_tokens: None,
        reasoning_tokens: n("/completion_tokens_details/reasoning_tokens"),
    }
}

impl Parser {
    pub(super) fn new(redact_errors: bool) -> Self {
        Self {
            redact_errors,
            ..Self::default()
        }
    }

    fn chunk(&mut self, v: &Value, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            let st = |k: &str| e.get(k).and_then(Value::as_str);
            let code = e.get("code").and_then(|c| {
                c.as_str()
                    .map(str::to_owned)
                    .or_else(|| c.as_u64().map(|n| n.to_string()))
            });
            let message = if self.redact_errors {
                "server reported a chat stream error"
            } else {
                st("message").unwrap_or("")
            };
            return Err(stream_error(st("type"), code.as_deref(), message));
        }
        if !self.started {
            self.started = true;
            self.model = v.get("model").and_then(Value::as_str).map(str::to_owned);
            out.push(StreamEvent::Start {
                model: self.model.clone(),
            });
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            self.usage.merge(&parse_usage(u));
            out.push(StreamEvent::Usage { usage: self.usage });
        }
        let Some(choice) = v
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
        else {
            return Ok(());
        };
        if let Some(r) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(r.to_owned());
        }
        let Some(delta) = choice.get("delta") else {
            return Ok(());
        };
        if let Some(t) = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            self.text.push_str(t);
            out.push(StreamEvent::TextDelta { text: t.to_owned() });
        }
        for key in ["reasoning_content", "reasoning"] {
            if let Some(t) = delta
                .get(key)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
            {
                self.reasoning.push_str(t);
                out.push(StreamEvent::ReasoningDelta { text: t.to_owned() });
            }
        }
        if let Some(t) = delta.get("refusal").and_then(Value::as_str) {
            self.refusal.push_str(t);
        }
        for tc in delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let idx = tc
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(self.calls.len() as u64);
            let f = tc.get("function");
            let name = f
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = f.and_then(|f| f.get("arguments")).and_then(|a| {
                // A few servers send arguments as an object, not a string.
                a.as_str()
                    .map(str::to_owned)
                    .or_else(|| a.is_object().then(|| a.to_string()))
            });
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let call = self.calls.entry(idx).or_insert_with(|| Call {
                id: id.map_or_else(|| format!("call_{idx}"), str::to_owned),
                name: String::new(),
                args: String::new(),
            });
            let is_new = call.name.is_empty() && !name.is_empty();
            if is_new {
                call.name = name.to_owned();
                out.push(StreamEvent::ToolCallStart {
                    id: call.id.clone(),
                    name: call.name.clone(),
                });
            }
            if let Some(a) = args.filter(|a| !a.is_empty()) {
                call.args.push_str(&a);
                out.push(StreamEvent::ToolCallDelta {
                    id: call.id.clone(),
                    json: a,
                });
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> AssistantTurn {
        let calls: Vec<Call> = std::mem::take(&mut self.calls).into_values().collect();
        let mut content = Vec::new();
        if !self.reasoning.is_empty() {
            content.push(ContentBlock::Reasoning {
                text: std::mem::take(&mut self.reasoning),
                opaque: None,
            });
        }
        if !self.text.is_empty() {
            content.push(ContentBlock::Text {
                text: self.text.clone(),
            });
        }
        let mut tool_calls = Vec::new();
        for c in &calls {
            let parsed = parse_tool_input(&c.args);
            content.push(ContentBlock::ToolCall {
                id: c.id.clone(),
                name: c.name.clone(),
                input: parsed
                    .clone()
                    .unwrap_or_else(|_| Value::Object(serde_json::Map::new())),
            });
            tool_calls.push(ToolCall {
                id: c.id.clone(),
                name: c.name.clone(),
                input: parsed,
            });
        }
        let triples: Vec<(String, String, String)> = calls
            .iter()
            .map(|c| (c.id.clone(), c.name.clone(), c.args.clone()))
            .collect();
        // Built here rather than received, so it is stored in canonical
        // form and replays with the same bytes whatever the build.
        let native = crate::canonical::to_raw(&assistant_value(&self.text, &triples))
            .ok()
            .map(|item| NativeContent {
                dialect: Dialect::ChatCompletions,
                items: vec![item],
            });
        let refusal = std::mem::take(&mut self.refusal);
        let stop_reason = match self.finish_reason.as_deref() {
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal {
                category: Some("content_filter".to_owned()),
                explanation: (!refusal.is_empty()).then_some(refusal),
            },
            _ if !tool_calls.is_empty() => StopReason::ToolUse,
            _ if !refusal.is_empty() => StopReason::Refusal {
                category: None,
                explanation: Some(refusal),
            },
            Some("stop") | None => StopReason::EndTurn,
            Some("tool_calls") | Some("function_call") => StopReason::ToolUse,
            Some(_) if self.redact_errors => {
                StopReason::Other("unknown chat finish reason".to_owned())
            }
            Some(other) => StopReason::Other(other.to_owned()),
        };
        AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
                native,
            },
            stop_reason,
            usage: self.usage,
            model: self.model.clone(),
            tool_calls,
        }
    }

    fn done(&mut self, out: &mut Vec<StreamEvent>) {
        for c in self.calls.values() {
            out.push(StreamEvent::ToolCallEnd {
                call: ToolCall {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    input: parse_tool_input(&c.args),
                },
            });
        }
        let turn = self.finish();
        out.push(StreamEvent::Done { turn });
    }
}

impl EventParser for Parser {
    fn on_event(&mut self, ev: SseEvent, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let data = ev.data.trim();
        if data == "[DONE]" {
            self.done(out);
            return Ok(());
        }
        if data.is_empty() {
            return Ok(());
        }
        let v: Value = serde_json::from_str(data).map_err(|error| {
            let message = if self.redact_errors {
                "chat stream chunk is not valid JSON".to_owned()
            } else {
                format!("chunk is not JSON: {error}")
            };
            LlmError::Protocol(message)
        })?;
        self.chunk(&v, out)
    }

    fn on_eof(&mut self, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        // Some servers close without `[DONE]`; accept that once a finish
        // reason has arrived.
        if self.finish_reason.is_some() {
            self.done(out);
            Ok(())
        } else {
            Err(LlmError::Network(
                "the stream ended before a finish reason".to_owned(),
            ))
        }
    }
}
