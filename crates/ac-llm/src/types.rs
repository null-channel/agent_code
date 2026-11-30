//! Provider-neutral request types: messages, content blocks, tools, effort.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;

/// Who wrote a message. Tool results travel in `User` messages, as
/// [`ContentBlock::ToolResult`] blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

/// The wire dialect a native payload belongs to. A provider replays a
/// native payload only when the dialect matches its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    /// Anthropic Messages API.
    AnthropicMessages,
    /// OpenAI Responses API.
    OpenAiResponses,
    /// OpenAI-style Chat Completions.
    ChatCompletions,
}

/// A provider's opaque reasoning payload, kept so it can be sent back
/// byte-for-byte on the next request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpaqueReasoning {
    pub dialect: Dialect,
    /// The provider's own JSON for this reasoning item, exactly as received.
    /// Stored as a JSON string so its bytes survive serialisation.
    #[serde(with = "raw_text")]
    pub payload: Box<RawValue>,
}

impl PartialEq for OpaqueReasoning {
    fn eq(&self, other: &Self) -> bool {
        self.dialect == other.dialect && self.payload.get() == other.payload.get()
    }
}

/// Serialise raw JSON as a string holding its exact text. A plain
/// `RawValue` cannot pass through internally tagged enums, and a parsed
/// value would not keep the bytes.
mod raw_text {
    use serde::{Deserialize, Deserializer, Serializer};
    use serde_json::value::RawValue;

    pub fn serialize<S: Serializer>(v: &RawValue, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(v.get())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Box<RawValue>, D::Error> {
        let text = String::deserialize(d)?;
        RawValue::from_string(text).map_err(serde::de::Error::custom)
    }
}

mod raw_text_vec {
    use serde::{Deserialize, Deserializer, Serializer};
    use serde_json::value::RawValue;

    pub fn serialize<S: Serializer>(v: &[Box<RawValue>], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|r| r.get()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Box<RawValue>>, D::Error> {
        let texts = Vec::<String>::deserialize(d)?;
        texts
            .into_iter()
            .map(|t| RawValue::from_string(t).map_err(serde::de::Error::custom))
            .collect()
    }
}

/// One part of a tool result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolResultContent {
    Text {
        text: String,
    },
    /// A base64-encoded image.
    Image {
        media_type: String,
        data: String,
    },
}

/// A content block in a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    /// A base64-encoded image (`media_type` such as `image/png`).
    Image {
        media_type: String,
        data: String,
    },
    /// A tool call made by the model.
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    /// The result of a tool call, sent back in a user message.
    ToolResult {
        call_id: String,
        content: Vec<ToolResultContent>,
        #[serde(default)]
        is_error: bool,
    },
    /// Model reasoning. `text` is the readable summary (may be empty);
    /// `opaque` is the provider's payload to replay unchanged.
    Reasoning {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opaque: Option<OpaqueReasoning>,
    },
}

/// The exact items a provider returned for an assistant message, in its own
/// wire format. Replayed verbatim when the next request goes to a provider
/// of the same dialect.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeContent {
    pub dialect: Dialect,
    /// Stored as JSON strings so their bytes survive serialisation.
    #[serde(with = "raw_text_vec")]
    pub items: Vec<Box<RawValue>>,
}

impl PartialEq for NativeContent {
    fn eq(&self, other: &Self) -> bool {
        self.dialect == other.dialect
            && self.items.len() == other.items.len()
            && self
                .items
                .iter()
                .zip(&other.items)
                .all(|(a, b)| a.get() == b.get())
    }
}

/// A message in the conversation history.
///
/// Assistant messages come from [`crate::AssistantTurn::message`] and must be
/// appended to history as they are and never edited: several providers
/// reject or degrade on altered reasoning. History is append-only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
    /// Set on assistant messages produced by a provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeContent>,
}

impl Message {
    /// A user message with one text block.
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentBlock::Text { text: text.into() }],
            native: None,
        }
    }

    /// A user message with the given blocks.
    pub fn user(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::User,
            content,
            native: None,
        }
    }

    /// A user message carrying one tool result. Consecutive tool-result
    /// messages are merged into one request message by every provider.
    pub fn tool_result(
        call_id: impl Into<String>,
        text: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self::user(vec![ContentBlock::ToolResult {
            call_id: call_id.into(),
            content: vec![ToolResultContent::Text { text: text.into() }],
            is_error,
        }])
    }

    /// Native items to replay for `dialect`, if this message carries them.
    pub fn native_for(&self, dialect: Dialect) -> Option<&[Box<RawValue>]> {
        self.native
            .as_ref()
            .filter(|n| n.dialect == dialect)
            .map(|n| n.items.as_slice())
    }
}

/// A tool the model may call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    /// JSON Schema for the tool input.
    pub input_schema: Value,
}

/// How hard the model should think. Providers map this to their own scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// Lifetime requested for prompt-cache entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheTtl {
    /// The provider's default short lifetime (Anthropic: 5 minutes).
    #[default]
    Short,
    /// The provider's longer lifetime (Anthropic: 1 hour).
    Long,
}

/// Prompt-cache hints. Providers that cache automatically ignore them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheHint {
    pub enabled: bool,
    pub ttl: CacheTtl,
}

impl Default for CacheHint {
    fn default() -> Self {
        Self {
            enabled: true,
            ttl: CacheTtl::Short,
        }
    }
}

/// One request to a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRequest {
    /// Model id without the provider prefix (for example `claude-opus-5-5`).
    pub model: String,
    /// System text. Keep it stable across a session so caching works.
    #[serde(default)]
    pub system: Option<String>,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub tools: Vec<ToolDefinition>,
    #[serde(default)]
    pub effort: Option<Effort>,
    /// Output token limit. Providers pick a default when unset.
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub cache: CacheHint,
}

impl ModelRequest {
    pub fn new(model: impl Into<String>, messages: Vec<Message>) -> Self {
        Self {
            model: model.into(),
            system: None,
            messages,
            tools: Vec::new(),
            effort: None,
            max_output_tokens: None,
            cache: CacheHint::default(),
        }
    }
}

/// A model as listed by a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Model id without the provider prefix.
    pub id: String,
    pub display_name: Option<String>,
    /// Context window in tokens, when the provider reports it.
    pub context_window: Option<u64>,
    /// Maximum output tokens, when the provider reports it.
    pub max_output_tokens: Option<u64>,
}
