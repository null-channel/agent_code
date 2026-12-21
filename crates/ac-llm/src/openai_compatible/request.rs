//! Builds a Chat Completions request body (`POST /chat/completions`).
//!
//! The body is encoded canonically (see `crate::canonical`): keys sorted at
//! every depth, with stored native assistant messages embedded verbatim.

use serde::Serialize;
use serde_json::{Value, json};

use crate::canonical::{self, Node};
use crate::error::LlmError;
use crate::types::{ContentBlock, Dialect, Message, ModelRequest, Role, ToolResultContent};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    pub stream_usage: bool,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct Function<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a Value,
}

#[derive(Serialize)]
struct WireTool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: Function<'a>,
}

#[derive(Serialize)]
struct Body<'a> {
    model: &'a str,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    /// `max_tokens` rather than `max_completion_tokens`: it is what most
    /// compatible servers accept.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<WireTool<'a>>,
}

pub(crate) fn build(req: &ModelRequest, s: Settings, streaming: bool) -> Result<String, LlmError> {
    let mut defs: Vec<_> = req.tools.iter().collect();
    defs.sort_by(|a, b| a.name.cmp(&b.name));
    let mut messages = Vec::new();
    if let Some(sys) = req.system.as_deref().filter(|t| !t.is_empty()) {
        messages.push(Node::Value(json!({"role": "system", "content": sys})));
    }
    convert(&req.messages, &mut messages)?;
    let body = Body {
        model: &req.model,
        stream: streaming,
        stream_options: (streaming && s.stream_usage).then_some(StreamOptions {
            include_usage: true,
        }),
        max_tokens: req.max_output_tokens,
        reasoning_effort: req.effort.map(|e| e.as_str()),
        tools: defs
            .into_iter()
            .map(|t| WireTool {
                kind: "function",
                function: Function {
                    name: &t.name,
                    description: &t.description,
                    parameters: &t.input_schema,
                },
            })
            .collect(),
    };
    canonical::to_string(&Node::object_with(
        &body,
        vec![("messages", Node::Array(messages))],
    )?)
}

fn convert(msgs: &[Message], out: &mut Vec<Node>) -> Result<(), LlmError> {
    let mut i = 0;
    while i < msgs.len() {
        let m = &msgs[i];
        if m.role == Role::Assistant {
            match m.native_for(Dialect::ChatCompletions) {
                // Stored native messages are replayed byte-for-byte.
                Some(items) => out.extend(items.iter().cloned().map(Node::Raw)),
                None => {
                    if let Some(v) = assistant(&m.content)? {
                        out.push(v);
                    }
                }
            }
            i += 1;
            continue;
        }
        // Tool messages must directly follow the assistant message that
        // asked for them, so they go before any other user content.
        let mut tools = Vec::new();
        let mut parts = Vec::new();
        while i < msgs.len() && msgs[i].role == Role::User {
            for b in &msgs[i].content {
                match b {
                    ContentBlock::ToolResult {
                        call_id, content, ..
                    } => {
                        let text: Vec<&str> = content
                            .iter()
                            .map(|c| match c {
                                ToolResultContent::Text { text } => text.as_str(),
                                ToolResultContent::Image { .. } => "[image omitted]",
                            })
                            .collect();
                        tools.push(Node::Value(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": text.join("\n"),
                        })));
                    }
                    ContentBlock::Text { text } if !text.is_empty() => {
                        parts.push(json!({"type": "text", "text": text}));
                    }
                    ContentBlock::Image { media_type, data } => parts.push(json!({
                        "type": "image_url",
                        "image_url": {"url": format!("data:{media_type};base64,{data}")},
                    })),
                    _ => {}
                }
            }
            i += 1;
        }
        out.extend(tools);
        if !parts.is_empty() {
            // Plain string content when there is only text: the widest
            // supported form.
            let content = if parts.iter().all(|p| p["type"] == "text") {
                let t: Vec<&str> = parts.iter().filter_map(|p| p["text"].as_str()).collect();
                Value::String(t.join("\n"))
            } else {
                Value::Array(parts)
            };
            out.push(Node::Value(json!({"role": "user", "content": content})));
        }
    }
    Ok(())
}

/// The assistant message as Chat Completions expects it back.
pub(crate) fn assistant_value(text: &str, calls: &[(String, String, String)]) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("role".to_owned(), json!("assistant"));
    m.insert(
        "content".to_owned(),
        if text.is_empty() {
            Value::Null
        } else {
            json!(text)
        },
    );
    if !calls.is_empty() {
        let tc: Vec<Value> = calls
            .iter()
            .map(|(id, name, args)| {
                json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}})
            })
            .collect();
        m.insert("tool_calls".to_owned(), Value::Array(tc));
    }
    Value::Object(m)
}

fn assistant(blocks: &[ContentBlock]) -> Result<Option<Node>, LlmError> {
    let mut text = String::new();
    let mut calls = Vec::new();
    for b in blocks {
        match b {
            ContentBlock::Text { text: t } => text.push_str(t),
            ContentBlock::ToolCall { id, name, input } => {
                calls.push((id.clone(), name.clone(), canonical::value_to_string(input)?));
            }
            _ => {}
        }
    }
    if text.is_empty() && calls.is_empty() {
        return Ok(None);
    }
    Ok(Some(Node::Value(assistant_value(&text, &calls))))
}
