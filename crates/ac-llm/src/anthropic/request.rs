//! Builds the Messages API request body.
//!
//! Rules (from the `claude-api` skill reference): always stream; adaptive
//! thinking with a display setting, depth only through
//! `output_config.effort`; no thinking budget, sampling parameters,
//! assistant prefill or forced `tool_choice`; tools, then system, then
//! messages in a deterministic order with cache breakpoints; client tools
//! request eager input streaming; all tool results for one assistant
//! message go back in one user message; assistant content is replayed
//! unchanged.

use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::config::ThinkingDisplay;
use crate::error::LlmError;
use crate::types::{
    CacheTtl, ContentBlock, Dialect, Message, ModelRequest, Role, ToolResultContent,
};

/// Output limit used when the request does not set one. Large limits are
/// safe because the request always streams.
pub(crate) const DEFAULT_MAX_TOKENS: u32 = 64_000;

/// Beta header value for the server-side refusal fallback.
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Models for which the reference says to send `fallbacks` by default.
/// (Claude Haiku 5.5 has no server-side fallback; other models are not
/// listed by the reference.)
pub const FALLBACK_MODELS: &[&str] = &[
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
];

/// Per-provider settings that shape the body.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    pub refusal_fallback: bool,
    pub thinking_display: ThinkingDisplay,
    pub eager_input_streaming: bool,
}

#[derive(Serialize)]
struct CacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    ttl: Option<&'static str>,
}

#[derive(Serialize)]
struct Thinking {
    #[serde(rename = "type")]
    kind: &'static str,
    display: &'static str,
}

#[derive(Serialize)]
struct OutputConfig {
    effort: &'static str,
}

#[derive(Serialize)]
struct WireTool<'a> {
    name: &'a str,
    description: &'a str,
    input_schema: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    eager_input_streaming: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
}

#[derive(Serialize)]
struct SystemBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
}

#[derive(Serialize)]
struct WireMessage {
    role: &'static str,
    content: Vec<Box<RawValue>>,
}

#[derive(Serialize)]
struct Body<'a> {
    model: &'a str,
    max_tokens: u32,
    stream: bool,
    thinking: Thinking,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_config: Option<OutputConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fallbacks: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<WireTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<Vec<SystemBlock<'a>>>,
    messages: Vec<WireMessage>,
}

/// A built request: the JSON body and the beta header values it needs.
#[derive(Debug)]
pub(crate) struct Built {
    pub body: String,
    pub betas: Vec<&'static str>,
}

pub(crate) fn build(req: &ModelRequest, s: Settings) -> Result<Built, LlmError> {
    let ttl = match req.cache.ttl {
        CacheTtl::Short => None,
        CacheTtl::Long => Some("1h"),
    };
    let breakpoint = || {
        req.cache.enabled.then_some(CacheControl {
            kind: "ephemeral",
            ttl,
        })
    };

    // Deterministic tool order: sorted by name.
    let mut defs: Vec<_> = req.tools.iter().collect();
    defs.sort_by(|a, b| a.name.cmp(&b.name));
    let mut tools: Vec<WireTool<'_>> = defs
        .into_iter()
        .map(|t| WireTool {
            name: &t.name,
            description: &t.description,
            input_schema: &t.input_schema,
            eager_input_streaming: s.eager_input_streaming.then_some(true),
            cache_control: None,
        })
        .collect();

    let system_text = req.system.as_deref().filter(|t| !t.is_empty());
    // One explicit breakpoint at the end of the static prefix: the system
    // block (which also covers tools), or the last tool when there is no
    // system text. The growing conversation is covered by top-level
    // automatic caching.
    let system = system_text.map(|text| {
        vec![SystemBlock {
            kind: "text",
            text,
            cache_control: breakpoint(),
        }]
    });
    if system.is_none()
        && let Some(last) = tools.last_mut()
    {
        last.cache_control = breakpoint();
    }

    let fallback = s.refusal_fallback && FALLBACK_MODELS.contains(&req.model.as_str());
    let body = Body {
        model: &req.model,
        max_tokens: req.max_output_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
        stream: true,
        thinking: Thinking {
            kind: "adaptive",
            display: match s.thinking_display {
                ThinkingDisplay::Summarized => "summarized",
                ThinkingDisplay::Omitted => "omitted",
            },
        },
        output_config: req.effort.map(|e| OutputConfig { effort: e.as_str() }),
        fallbacks: fallback.then_some("default"),
        cache_control: breakpoint(),
        tools,
        system,
        messages: messages(&req.messages)?,
    };
    let body = serde_json::to_string(&body)
        .map_err(|e| LlmError::InvalidRequest(format!("could not encode request: {e}")))?;
    let betas = if fallback {
        vec![FALLBACK_BETA]
    } else {
        Vec::new()
    };
    Ok(Built { body, betas })
}

fn raw(v: &Value) -> Result<Box<RawValue>, LlmError> {
    serde_json::value::to_raw_value(v)
        .map_err(|e| LlmError::InvalidRequest(format!("could not encode content: {e}")))
}

fn messages(msgs: &[Message]) -> Result<Vec<WireMessage>, LlmError> {
    if let Some(last) = msgs.last()
        && last.role == Role::Assistant
        && last.native_for(Dialect::AnthropicMessages).is_none()
    {
        return Err(LlmError::InvalidRequest(
            "the conversation ends with an assistant message that no provider produced; \
             assistant prefill is not supported"
                .to_owned(),
        ));
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < msgs.len() {
        let m = &msgs[i];
        if m.role == Role::Assistant {
            let content = match m.native_for(Dialect::AnthropicMessages) {
                Some(items) => items.to_vec(),
                None => assistant_blocks(&m.content)?,
            };
            if !content.is_empty() {
                out.push(WireMessage {
                    role: "assistant",
                    content,
                });
            }
            i += 1;
            continue;
        }
        // Merge a run of user messages into one, tool results first, so the
        // results for one assistant message always travel together.
        let mut results = Vec::new();
        let mut rest = Vec::new();
        while i < msgs.len() && msgs[i].role == Role::User {
            for b in &msgs[i].content {
                match b {
                    ContentBlock::ToolResult { .. } => results.push(user_block(b)?),
                    _ => {
                        if let Some(v) = user_block_opt(b)? {
                            rest.push(v);
                        }
                    }
                }
            }
            i += 1;
        }
        results.extend(rest);
        if !results.is_empty() {
            out.push(WireMessage {
                role: "user",
                content: results,
            });
        }
    }
    Ok(out)
}

fn user_block(b: &ContentBlock) -> Result<Box<RawValue>, LlmError> {
    user_block_opt(b)?.ok_or_else(|| LlmError::InvalidRequest("empty content block".to_owned()))
}

fn image(media_type: &str, data: &str) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}})
}

fn user_block_opt(b: &ContentBlock) -> Result<Option<Box<RawValue>>, LlmError> {
    let v = match b {
        ContentBlock::Text { text } if text.is_empty() => return Ok(None),
        ContentBlock::Text { text } => json!({"type": "text", "text": text}),
        ContentBlock::Image { media_type, data } => image(media_type, data),
        ContentBlock::ToolResult {
            call_id,
            content,
            is_error,
        } => {
            let parts: Vec<Value> = content
                .iter()
                .filter_map(|c| match c {
                    ToolResultContent::Text { text } if text.is_empty() => None,
                    ToolResultContent::Text { text } => Some(json!({"type": "text", "text": text})),
                    ToolResultContent::Image { media_type, data } => Some(image(media_type, data)),
                })
                .collect();
            let mut v = json!({"type": "tool_result", "tool_use_id": call_id, "content": parts});
            if *is_error && let Some(o) = v.as_object_mut() {
                o.insert("is_error".to_owned(), Value::Bool(true));
            }
            v
        }
        ContentBlock::ToolCall { id, name, input } => {
            json!({"type": "tool_use", "id": id, "name": name, "input": input})
        }
        ContentBlock::Reasoning { .. } => return Ok(None),
    };
    raw(&v).map(Some)
}

fn assistant_blocks(blocks: &[ContentBlock]) -> Result<Vec<Box<RawValue>>, LlmError> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            ContentBlock::Reasoning {
                opaque: Some(o), ..
            } if o.dialect == Dialect::AnthropicMessages => out.push(o.payload.clone()),
            // Reasoning from another provider cannot be replayed here.
            ContentBlock::Reasoning { .. } | ContentBlock::ToolResult { .. } => {}
            other => {
                if let Some(v) = user_block_opt(other)? {
                    out.push(v);
                }
            }
        }
    }
    Ok(out)
}
