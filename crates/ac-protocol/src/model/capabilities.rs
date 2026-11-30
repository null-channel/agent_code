//! Driver capabilities, permission modes and configuration options
//! (agents.md section 4).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::open_enum;

/// What a driver can do for a session. Clients read these and hide what is
/// not supported; the server refuses unsupported calls with `unsupported`
/// (-32005). A capability not declared is never faked.
///
/// Every member defaults to "not supported" when absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    /// The session can be reopened after a server or driver restart.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub resume: bool,
    /// Input can be added to a running turn (`turn/steer`).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub steer: bool,
    /// The session can be forked from a turn (`session/fork`).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub fork: bool,
    /// What the driver can rewind on `workspace/revert`.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub rewind: Rewind,
    /// `image` content blocks are accepted.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub images: bool,
    /// How much reasoning the agent shows.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub reasoning: Reasoning,
    /// The agent emits `plan` items.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub plan: bool,
    /// The agent opens `question` requests.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub questions: bool,
    /// The agent runs subagents, whose items carry `parent_id`.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub subagents: bool,
    /// How detailed the token usage it reports is.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub usage: UsageDetail,
    /// How it reports cost.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub cost: CostDetail,
    /// The agent reports rate-limit state.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub rate_limits: bool,
    /// The driver accepts MCP server definitions from the server.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub mcp_passthrough: bool,
    /// How an agent file's body can be applied to the system prompt.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub system_prompt: SystemPrompt,
    /// The permission modes the driver enforces natively. Only these may be
    /// set; `ask` is the fallback.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub permission_modes: Vec<PermissionMode>,
    /// Model, effort and driver-specific options with their allowed values.
    /// On a session this is authoritative for what can be set now (it may
    /// change during the session, for example effort choices that depend on
    /// the model; see `session.updated`). `AgentInfo.models` and
    /// `AgentInfo.config` are only what a probe saw before any session
    /// existed.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: Vec<ConfigOption>,
    /// Slash commands the agent accepts at the start of prompt text (for
    /// example `/compact`), for completion in clients. The text is passed to
    /// the agent unchanged. Empty when none.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub commands: Vec<SlashCommand>,
}

/// A slash command an agent accepts in prompt text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlashCommand {
    /// The command without the leading slash, for example `compact`.
    pub name: String,
    /// One sentence about what it does. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

open_enum! {
    /// What a driver can rewind (agents.md section 10).
    #[default = None]
    pub enum Rewind {
        /// Nothing. `workspace/revert` needs `files_only`.
        None = "none",
        /// The conversation; the server restores files.
        Conversation = "conversation",
        /// The conversation and files; the server verifies files against its
        /// checkpoint.
        ConversationAndFiles = "conversation_and_files",
    }
}

open_enum! {
    /// How much of its reasoning an agent shows.
    #[default = None]
    pub enum Reasoning {
        /// None.
        None = "none",
        /// Summaries (`reasoning` items with `summarized: true`).
        Summary = "summary",
        /// The full reasoning.
        Full = "full",
    }
}

open_enum! {
    /// How detailed the token usage an agent reports is.
    #[default = None]
    pub enum UsageDetail {
        /// No usage.
        None = "none",
        /// Only context fill.
        ContextOnly = "context_only",
        /// Token counts per turn.
        PerTurn = "per_turn",
        /// Token counts per turn and per model.
        PerModel = "per_model",
    }
}

open_enum! {
    /// How an agent reports cost.
    #[default = None]
    pub enum CostDetail {
        /// Not at all; the server may estimate it.
        None = "none",
        /// Per turn, derived by the driver from a running total the harness
        /// reports (drivers always report per-turn figures); a cost may be
        /// attributed to a turn late.
        Cumulative = "cumulative",
        /// Per turn, as the harness reports it.
        PerTurn = "per_turn",
    }
}

open_enum! {
    /// How an agent file's body can be applied to the system prompt.
    #[default = None]
    pub enum SystemPrompt {
        /// It cannot.
        None = "none",
        /// Appended to the harness's own prompt.
        Append = "append",
        /// Replaces the prompt.
        Replace = "replace",
    }
}

open_enum! {
    /// One permission vocabulary across drivers (agents.md section 4).
    #[default = Ask]
    pub enum PermissionMode {
        /// Ask before edits and commands. The fallback when a requested mode
        /// is unsupported.
        Ask = "ask",
        /// File edits are allowed; commands still ask.
        AcceptEdits = "accept_edits",
        /// Read-only: the agent proposes and changes nothing.
        Plan = "plan",
        /// The harness decides with its own sandbox or classifier.
        Auto = "auto",
        /// No prompts. Shown with a warning.
        FullAccess = "full_access",
    }
}

/// A configurable setting a driver offers, such as `model` or `effort`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigOption {
    /// The key used in `session/set_config` and `SessionConfig`. The keys
    /// `model`, `effort` and `permission_mode` are shared across drivers;
    /// others are driver-defined.
    pub key: String,
    /// A short name for display.
    pub label: String,
    /// A sentence explaining it. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What sort of value it takes.
    pub kind: ConfigOptionKind,
    /// The allowed values for `select`. Empty for other kinds.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub choices: Vec<ConfigChoice>,
    /// The value used when none is set. Absent when the driver decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<ConfigValue>,
}

open_enum! {
    /// What sort of value a config option takes.
    pub enum ConfigOptionKind {
        /// One of `choices`.
        Select = "select",
        /// `true` or `false`.
        Boolean = "boolean",
        /// Free text.
        Text = "text",
        /// A number.
        Number = "number",
    }
}

/// One allowed value of a `select` option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigChoice {
    /// The value to send.
    pub value: ConfigValue,
    /// How it is shown.
    pub label: String,
    /// A sentence explaining it. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A config value: a string, boolean or number.
///
/// There is one number variant, so a value written by a JavaScript client
/// (where `1` and `1.0` are the same number) compares equal to the value the
/// server stores. A number with no fractional part is written without one.
///
/// Readers also accept any other JSON value (an array, an object, `null`
/// inside a list) as [`ConfigValue::Other`] and write it back unchanged, so a
/// value kind added later never makes a session unparseable. Writers in
/// protocol version 1 send only booleans, numbers and strings, which is all
/// the schema lists.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ConfigValue {
    /// A boolean.
    Bool(bool),
    /// A number.
    Number(f64),
    /// A string.
    String(String),
    /// Any other JSON value, kept as received.
    Other(serde_json::Value),
}

impl JsonSchema for ConfigValue {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ConfigValue".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A config value: a string, boolean or number.\n\nOne number type, so `1` and `1.0` are equal. Readers must also accept any other JSON value (a kind added later) and keep it unchanged.",
            "anyOf": [
                { "description": "A boolean.", "type": "boolean" },
                { "description": "A number.", "type": "number" },
                { "description": "A string.", "type": "string" }
            ]
        })
    }
}

impl Serialize for ConfigValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        /// Integers up to 2^53 are exact in an `f64` and in JavaScript.
        const MAX_SAFE: f64 = 9_007_199_254_740_992.0;
        match self {
            Self::Bool(b) => s.serialize_bool(*b),
            // Integral and within +-2^53, so the cast is exact.
            Self::Number(n) if n.fract() == 0.0 && n.abs() <= MAX_SAFE => {
                s.serialize_i64(*n as i64)
            }
            Self::Number(n) => s.serialize_f64(*n),
            Self::String(v) => s.serialize_str(v),
            Self::Other(v) => v.serialize(s),
        }
    }
}

impl ConfigValue {
    /// The string, if this is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// The number, if this is one.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// The boolean, if this is one.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

impl From<&str> for ConfigValue {
    fn from(s: &str) -> Self {
        Self::String(s.to_owned())
    }
}

impl From<bool> for ConfigValue {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<f64> for ConfigValue {
    fn from(n: f64) -> Self {
        Self::Number(n)
    }
}

open_enum! {
    /// When a config change takes effect. The server acts on this instead of
    /// knowing which driver it talks to. A server that meets an unknown value
    /// treats it as `restart_required`.
    pub enum ConfigEffect {
        /// Now, including for a running turn.
        Immediate = "immediate",
        /// From the next turn.
        NextTurn = "next_turn",
        /// After the driver session is reopened; the server does that between
        /// turns.
        RestartRequired = "restart_required",
    }
}
