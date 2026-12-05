//! Requests the driver sends and their responses: `initialize`,
//! `thread/*`, `turn/*`, `model/list` and `account/read`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `initialize` params.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    /// Who we are.
    pub client_info: ClientInfo,
    /// Negotiated capabilities.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<InitializeCapabilities>,
}

/// `ClientInfo`.
#[derive(Debug, Clone, Serialize)]
pub struct ClientInfo {
    /// Client name (shows up in Codex's user agent).
    pub name: String,
    /// Display title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Client version.
    pub version: String,
}

/// `InitializeCapabilities`. The driver uses only the stable API.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeCapabilities {
    /// Opt into experimental methods and fields. Always false here.
    pub experimental_api: bool,
    /// Notifications this connection does not want.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opt_out_notification_methods: Vec<String>,
}

/// `initialize` result.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InitializeResponse {
    /// For example `agentcode/0.173.0 (Arch Linux; x86_64) ...`; the token
    /// after the first `/` is Codex's version.
    pub user_agent: String,
    /// `$CODEX_HOME`.
    pub codex_home: String,
}

impl InitializeResponse {
    /// Codex's version, read from the user agent.
    pub fn codex_version(&self) -> Option<String> {
        let first = self.user_agent.split_whitespace().next()?;
        let (_, v) = first.split_once('/')?;
        (!v.is_empty()).then(|| v.to_owned())
    }
}

/// `thread/start` params (the fields the driver sets).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadStartParams {
    /// Working directory.
    pub cwd: String,
    /// Model override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `AskForApproval` (`untrusted`, `on-request`, `never`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<String>,
    /// `SandboxMode` (`read-only`, `workspace-write`, `danger-full-access`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    /// Appended instructions (an agent file's body).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer_instructions: Option<String>,
    /// Config overrides (`mcp_servers`, `model_reasoning_effort`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
    /// A thread that is not saved (the title request's).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ephemeral: Option<bool>,
}

/// `thread/resume` params.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadResumeParams {
    /// The thread.
    pub thread_id: String,
    /// Working directory.
    pub cwd: String,
    /// Model override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Approval policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<String>,
    /// Sandbox mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    /// Appended instructions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer_instructions: Option<String>,
    /// Config overrides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
    /// Do not send the history back: the server already has it.
    pub exclude_turns: bool,
}

/// `thread/fork` params.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadForkParams {
    /// The source thread.
    pub thread_id: String,
    /// Fork through this turn, inclusive. Absent for the whole thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_turn_id: Option<String>,
    /// Do not send the history back.
    pub exclude_turns: bool,
}

/// `thread/revert` params.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadRevertParams {
    /// The thread.
    pub thread_id: String,
    /// This turn and every later one are removed.
    pub before_turn_id: String,
}

/// The `thread` member of thread responses (only what the driver reads).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Thread {
    /// The thread id.
    pub id: String,
}

/// Result of `thread/start`, `thread/resume` and `thread/fork`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadOpenResponse {
    /// The thread.
    pub thread: Thread,
    /// The model in effect.
    pub model: Option<String>,
    /// The reasoning effort in effect.
    pub reasoning_effort: Option<String>,
    /// The approval policy in effect (`AskForApproval`: a string, or an
    /// object for `granular`).
    pub approval_policy: Option<Value>,
    /// The sandbox policy in effect (`SandboxPolicy`).
    pub sandbox: Option<Value>,
}

/// One `UserInput` element.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum UserInput {
    /// Text.
    Text {
        /// The text.
        text: String,
    },
    /// An image by URL (here always a `data:` URL).
    Image {
        /// The URL.
        url: String,
    },
}

/// `turn/start` params.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnStartParams {
    /// The thread.
    pub thread_id: String,
    /// The input.
    pub input: Vec<UserInput>,
    /// Model for this and later turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Reasoning effort for this and later turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Approval policy for this and later turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<String>,
    /// Sandbox policy for this and later turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<Value>,
    /// A JSON Schema the turn's final assistant message must follow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
}

/// `Turn` (only what the driver reads).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Turn {
    /// The turn id.
    pub id: String,
    /// `completed`, `interrupted`, `failed` or `inProgress`.
    pub status: String,
    /// The error of a failed turn.
    pub error: Option<TurnError>,
}

/// `TurnError`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TurnError {
    /// The message.
    pub message: String,
    /// More detail.
    pub additional_details: Option<String>,
    /// Codex's error code (a string or an object).
    pub codex_error_info: Option<Value>,
}

/// Result of `turn/start`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TurnStartResponse {
    /// The new turn.
    pub turn: Turn,
}

/// `turn/steer` params.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnSteerParams {
    /// The thread.
    pub thread_id: String,
    /// The input to add.
    pub input: Vec<UserInput>,
    /// Fails unless this is the active turn.
    pub expected_turn_id: String,
}

/// `turn/interrupt` params.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnInterruptParams {
    /// The thread.
    pub thread_id: String,
    /// The turn.
    pub turn_id: String,
}

/// `model/list` params.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelListParams {
    /// Page cursor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// `config/read` params.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigReadParams {
    /// The directory whose project layers apply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Whether the layers are returned too.
    pub include_layers: bool,
}

/// `config/read` result. `config` is Codex's effective configuration, with
/// the members of `config.toml` (snake case); the driver reads two of them
/// and keeps the rest as it came.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ConfigReadResponse {
    /// The effective configuration.
    pub config: serde_json::Map<String, Value>,
}

/// `model/list` result.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelListResponse {
    /// One page of models.
    pub data: Vec<Model>,
    /// The next page's cursor.
    pub next_cursor: Option<String>,
}

/// `Model`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Model {
    /// Catalog id.
    pub id: String,
    /// The model slug to pass as `model`.
    pub model: String,
    /// Display name.
    pub display_name: String,
    /// One sentence.
    pub description: String,
    /// Hidden from pickers.
    pub hidden: bool,
    /// Codex's default model.
    pub is_default: bool,
    /// The default effort.
    pub default_reasoning_effort: Option<String>,
    /// Efforts it accepts.
    pub supported_reasoning_efforts: Vec<ReasoningEffortOption>,
    /// `text`, `image`, `audio`. Absent means text and image.
    pub input_modalities: Option<Vec<String>>,
}

impl Model {
    /// The id to use as `model` (the slug, or the catalog id when empty).
    pub fn slug(&self) -> &str {
        if self.model.is_empty() {
            &self.id
        } else {
            &self.model
        }
    }

    /// True when it takes image input.
    pub fn takes_images(&self) -> bool {
        self.input_modalities
            .as_ref()
            .is_none_or(|m| m.iter().any(|x| x == "image"))
    }
}

/// `ReasoningEffortOption`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReasoningEffortOption {
    /// The effort value.
    pub reasoning_effort: String,
    /// One sentence.
    pub description: String,
}

/// `account/read` params.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAccountParams {
    /// Never asks Codex to refresh tokens.
    pub refresh_token: bool,
}

/// `account/read` result.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GetAccountResponse {
    /// The account, `null` when signed out.
    pub account: Option<Value>,
    /// Whether the active provider needs an OpenAI sign-in.
    pub requires_openai_auth: bool,
}

/// What `account/read` says, reduced to what a probe reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountKind {
    /// Signed in with ChatGPT (subscription billing).
    Chatgpt {
        /// The plan, for example `plus`.
        plan: Option<String>,
    },
    /// An API key (metered billing).
    ApiKey,
    /// Another provider's credentials (Bedrock, Vertex, ...).
    Other(String),
}

impl GetAccountResponse {
    /// The account's kind, `None` when signed out.
    pub fn kind(&self) -> Option<AccountKind> {
        let a = self.account.as_ref()?.as_object()?;
        let ty = a.get("type").and_then(Value::as_str).unwrap_or("");
        Some(match ty {
            "chatgpt" => AccountKind::Chatgpt {
                plan: a.get("planType").and_then(Value::as_str).map(str::to_owned),
            },
            "apiKey" => AccountKind::ApiKey,
            other => AccountKind::Other(other.to_owned()),
        })
    }
}
