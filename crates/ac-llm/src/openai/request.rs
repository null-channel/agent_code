//! Builds the Responses API request body (`POST /v1/responses`).
//!
//! Shapes from developers.openai.com/api/reference/resources/responses
//! (fetched 2026-11-29): `instructions`, `input` items (`EasyInputMessage`,
//! `function_call`, `function_call_output`, `reasoning`), function tools,
//! `reasoning.effort` / `reasoning.summary`, `store`, `include`.
//!
//! The body is encoded canonically (see `crate::canonical`): keys sorted at
//! every depth, with stored output items and reasoning items embedded
//! verbatim.

use serde::Serialize;
use serde_json::{Value, json};

use crate::canonical::{self, Node};
use crate::error::LlmError;
use crate::types::{ContentBlock, Dialect, Message, ModelRequest, Role, ToolResultContent};

#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub store: bool,
    pub reasoning_summary: String,
}

#[derive(Serialize)]
struct Reasoning<'a> {
    effort: &'static str,
    summary: &'a str,
}

#[derive(Serialize)]
struct WireTool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'a str,
    description: &'a str,
    parameters: &'a Value,
    strict: bool,
}

#[derive(Serialize)]
struct Body<'a> {
    model: &'a str,
    stream: bool,
    store: bool,
    include: [&'static str; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<Reasoning<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<WireTool<'a>>,
}

pub(crate) fn build(req: &ModelRequest, s: &Settings) -> Result<String, LlmError> {
    let mut defs: Vec<_> = req.tools.iter().collect();
    defs.sort_by(|a, b| a.name.cmp(&b.name));
    let body = Body {
        model: &req.model,
        stream: true,
        store: s.store,
        include: ["reasoning.encrypted_content"],
        instructions: req.system.as_deref().filter(|t| !t.is_empty()),
        max_output_tokens: req.max_output_tokens,
        // Sent only when an effort is chosen: non-reasoning models reject
        // the `reasoning` object.
        reasoning: req.effort.map(|e| Reasoning {
            effort: e.as_str(),
            summary: &s.reasoning_summary,
        }),
        tools: defs
            .into_iter()
            .map(|t| WireTool {
                kind: "function",
                name: &t.name,
                description: &t.description,
                parameters: &t.input_schema,
                strict: false,
            })
            .collect(),
    };
    canonical::to_string(&Node::object_with(
        &body,
        vec![("input", Node::Array(input(&req.messages)?))],
    )?)
}

fn data_url(media_type: &str, data: &str) -> String {
    format!("data:{media_type};base64,{data}")
}

fn input(msgs: &[Message]) -> Result<Vec<Node>, LlmError> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < msgs.len() {
        let m = &msgs[i];
        if m.role == Role::Assistant {
            match m.native_for(Dialect::OpenAiResponses) {
                // Stored output items are replayed byte-for-byte.
                Some(items) => out.extend(items.iter().cloned().map(Node::Raw)),
                None => assistant_items(&m.content, &mut out)?,
            }
            i += 1;
            continue;
        }
        let mut results = Vec::new();
        let mut parts = Vec::new();
        while i < msgs.len() && msgs[i].role == Role::User {
            for b in &msgs[i].content {
                match b {
                    ContentBlock::ToolResult {
                        call_id, content, ..
                    } => results.push(Node::Value(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": tool_output(content),
                    }))),
                    ContentBlock::Text { text } if !text.is_empty() => {
                        parts.push(json!({"type": "input_text", "text": text}));
                    }
                    ContentBlock::Image { media_type, data } => parts.push(json!({
                        "type": "input_image",
                        "image_url": data_url(media_type, data),
                    })),
                    _ => {}
                }
            }
            i += 1;
        }
        out.extend(results);
        if !parts.is_empty() {
            out.push(Node::Value(json!({"role": "user", "content": parts})));
        }
    }
    Ok(out)
}

fn tool_output(content: &[ToolResultContent]) -> Value {
    let has_image = content
        .iter()
        .any(|c| matches!(c, ToolResultContent::Image { .. }));
    if !has_image {
        let text: Vec<&str> = content
            .iter()
            .filter_map(|c| match c {
                ToolResultContent::Text { text } => Some(text.as_str()),
                ToolResultContent::Image { .. } => None,
            })
            .collect();
        return Value::String(text.join("\n"));
    }
    Value::Array(
        content
            .iter()
            .map(|c| match c {
                ToolResultContent::Text { text } => json!({"type": "input_text", "text": text}),
                ToolResultContent::Image { media_type, data } => {
                    json!({"type": "input_image", "image_url": data_url(media_type, data)})
                }
            })
            .collect(),
    )
}

fn assistant_items(blocks: &[ContentBlock], out: &mut Vec<Node>) -> Result<(), LlmError> {
    for b in blocks {
        match b {
            ContentBlock::Reasoning {
                opaque: Some(o), ..
            } if o.dialect == Dialect::OpenAiResponses => out.push(Node::Raw(o.payload.clone())),
            ContentBlock::Text { text } if !text.is_empty() => {
                out.push(Node::Value(json!({"role": "assistant", "content": text})));
            }
            // `arguments` is a JSON string; it is encoded canonically too.
            ContentBlock::ToolCall { id, name, input } => out.push(Node::Value(json!({
                "type": "function_call",
                "call_id": id,
                "name": name,
                "arguments": canonical::value_to_string(input)?,
            }))),
            _ => {}
        }
    }
    Ok(())
}
