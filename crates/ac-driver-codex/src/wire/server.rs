//! Requests the app-server sends to the client: approvals and questions.

use serde::Deserialize;
use serde_json::Value;

use super::from_value;

/// A server request, by method.
#[derive(Debug, Clone)]
pub enum ServerRequest {
    /// `item/commandExecution/requestApproval`.
    CommandApproval(CommandApprovalParams),
    /// `item/fileChange/requestApproval`.
    FileChangeApproval(FileChangeApprovalParams),
    /// `item/permissions/requestApproval`.
    PermissionsApproval(PermissionsApprovalParams),
    /// `item/tool/requestUserInput`.
    UserInput(UserInputParams),
    /// `mcpServer/elicitation/request`.
    Elicitation(ElicitationParams),
    /// Anything else (`item/tool/call`, `account/chatgptAuthTokens/refresh`,
    /// `attestation/generate`, the legacy `applyPatchApproval` and
    /// `execCommandApproval`, and methods added later). Answered with a
    /// JSON-RPC error: the driver never opts into any of them.
    Other(String),
}

/// `CommandExecutionRequestApprovalParams`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CommandApprovalParams {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// The `commandExecution` item.
    pub item_id: String,
    /// The command.
    pub command: Option<String>,
    /// Its working directory.
    pub cwd: Option<String>,
    /// `command`, `writeStdin`, `humanCommand`.
    pub kind: Option<String>,
    /// Why.
    pub reason: Option<String>,
    /// A rule that would allow similar commands from now on.
    pub proposed_execpolicy_amendment: Option<Vec<String>>,
    /// Allow/deny rules for hosts.
    pub proposed_network_policy_amendments: Option<Vec<NetworkPolicyAmendment>>,
    /// A managed-network prompt.
    pub network_approval_context: Option<NetworkApprovalContext>,
}

/// `NetworkPolicyAmendment`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct NetworkPolicyAmendment {
    /// The host.
    pub host: String,
    /// `allow` or `deny`.
    pub action: String,
}

/// `NetworkApprovalContext`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NetworkApprovalContext {
    /// The host.
    pub host: String,
    /// The protocol.
    pub protocol: String,
}

/// `FileChangeRequestApprovalParams`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileChangeApprovalParams {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// The `fileChange` item.
    pub item_id: String,
    /// Why.
    pub reason: Option<String>,
    /// Asks for writes under this root for the rest of the session.
    pub grant_root: Option<String>,
}

/// `PermissionsRequestApprovalParams`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionsApprovalParams {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// The item asking.
    pub item_id: String,
    /// Why.
    pub reason: Option<String>,
    /// `RequestPermissionProfile`: `{fileSystem?, network?}`. Granted back
    /// as is.
    pub permissions: Value,
}

/// `ToolRequestUserInputParams`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserInputParams {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// The tool call item.
    pub item_id: String,
    /// The questions.
    pub questions: Vec<UserInputQuestion>,
}

/// `ToolRequestUserInputQuestion`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserInputQuestion {
    /// Key in the answers.
    pub id: String,
    /// Short label.
    pub header: String,
    /// The question.
    pub question: String,
    /// Free text allowed besides the options.
    pub is_other: bool,
    /// The answer is secret.
    pub is_secret: bool,
    /// The choices.
    pub options: Option<Vec<UserInputOption>>,
}

/// `ToolRequestUserInputOption`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UserInputOption {
    /// The choice, also the answer string.
    pub label: String,
    /// More detail.
    pub description: String,
}

/// `McpServerElicitationRequestParams`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ElicitationParams {
    /// Thread.
    pub thread_id: String,
    /// Turn, when Codex could tell.
    pub turn_id: Option<String>,
    /// The MCP server asking.
    pub server_name: String,
    /// `form`, `openai/form`, `openaiForm` or `url`.
    pub mode: String,
    /// What to show.
    pub message: String,
    /// The form's JSON Schema (form modes).
    pub requested_schema: Option<Value>,
    /// The page to open (`url` mode).
    pub url: Option<String>,
}

impl ServerRequest {
    /// Reads a server request; unknown methods or params that do not fit
    /// become [`ServerRequest::Other`].
    pub fn parse(method: &str, params: Value) -> Self {
        let parsed = match method {
            "item/commandExecution/requestApproval" => {
                from_value(params).map(Self::CommandApproval)
            }
            "item/fileChange/requestApproval" => from_value(params).map(Self::FileChangeApproval),
            "item/permissions/requestApproval" => from_value(params).map(Self::PermissionsApproval),
            "item/tool/requestUserInput" => from_value(params).map(Self::UserInput),
            "mcpServer/elicitation/request" => from_value(params).map(Self::Elicitation),
            _ => None,
        };
        parsed.unwrap_or_else(|| Self::Other(method.to_owned()))
    }

    /// The thread the request is for (empty when not reported).
    pub fn thread_id(&self) -> &str {
        match self {
            Self::CommandApproval(p) => &p.thread_id,
            Self::FileChangeApproval(p) => &p.thread_id,
            Self::PermissionsApproval(p) => &p.thread_id,
            Self::UserInput(p) => &p.thread_id,
            Self::Elicitation(p) => &p.thread_id,
            Self::Other(_) => "",
        }
    }
}
