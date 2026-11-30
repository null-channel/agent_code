//! `turn/*` and `request/respond`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{RequestId, SessionId, TurnId};
use crate::model::{ContentBlock, Request, Resolution};

/// Params of `turn/start`. The only way a turn starts: drivers never start
/// turns by themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartParams {
    /// The session. Fails with `conflict` (-32004) while a turn is running.
    pub session_id: SessionId,
    /// The prompt. `image` blocks need the `images` capability and must
    /// include `data`; an image without `data` is `invalid_params`. The
    /// server records the blocks as the turn's
    /// `user_message` item and passes them to the driver unchanged.
    pub input: Vec<ContentBlock>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `turn/start`. Returned once the turn is recorded; its events
/// (`turn.started`, the `user_message` item, ...) follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartResult {
    /// The new turn.
    pub turn_id: TurnId,
}

/// Params of `turn/steer`. Needs the `steer` capability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnSteerParams {
    /// The session. Fails with `invalid_state` when no turn is running.
    pub session_id: SessionId,
    /// Input to add to the running turn. The server records it as a new
    /// `user_message` item in that turn and passes it to the driver
    /// unchanged. As for `turn/start`, an `image` block without `data` is
    /// `invalid_params`.
    pub input: Vec<ContentBlock>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `turn/steer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnSteerResult {
    /// The running turn the input was added to.
    pub turn_id: TurnId,
}

/// Params of `turn/interrupt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnInterruptParams {
    /// The session. Interrupting an idle session is not an error.
    pub session_id: SessionId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `turn/interrupt`. The turn then ends with `turn.completed`
/// and `stop_reason: interrupted`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnInterruptResult {
    /// The turn asked to stop. Absent when no turn was running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
}

/// Params of `request/respond`: the request and its resolution, nested
/// (`{session_id, request_id, resolution: {type: "option", option_id}}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RequestRespondParams {
    /// The session.
    pub session_id: SessionId,
    /// The request. Fails with `invalid_state` (-32007) unless it is open.
    pub request_id: RequestId,
    /// The answer: `option` for a permission request, `answers` for a
    /// question request, or `declined` for either. A resolution that does
    /// not fit the request's kind is `invalid_params`.
    pub resolution: Resolution,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `request/respond`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RequestRespondResult {
    /// The resolved request. `request.resolved` follows on the session feed.
    pub request: Request,
}
