//! Requests: something the agent is waiting on a person for.
//!
//! [`RequestBody`] is shared by the client-facing [`Request`] and the
//! driver-side [`crate::driver::DriverRequest`].

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{ItemId, RequestId, SessionId, TurnId};
use crate::model::agent::ClientKind;
use crate::timestamp::Timestamp;
use crate::{open_enum, open_union};

/// A permission or question the agent is waiting on. Session state, not tied
/// to a connection: any client with the `operate` scope can answer it. While
/// any request is open the session's status is `waiting`, whether or not a
/// turn is running.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Request {
    /// The request's id.
    pub id: RequestId,
    /// The session it belongs to.
    pub session_id: SessionId,
    /// The turn that opened it. Absent only if the driver opened it outside a
    /// turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// The tool call this is about. Absent when it is not about a tool call
    /// (for example a question).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    /// Whether the request survives the driver process dying.
    pub liveness: Liveness,
    /// Lifecycle state.
    pub status: RequestStatus,
    /// The kind and its fields.
    #[serde(flatten)]
    pub body: RequestBody,
    /// How it was answered (including `declined`). Absent while `open`, and
    /// when it `expired`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<Resolution>,
    /// Who answered it. Absent unless `resolved`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<ResolvedBy>,
    /// When it opened.
    pub created_at: Timestamp,
    /// When it was resolved or expired. Absent while `open`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<Timestamp>,
}

open_enum! {
    /// Whether a request survives the driver process. A reader that meets an
    /// unknown value treats it as `live`.
    pub enum Liveness {
        /// Lost if the driver process dies; it then becomes `expired`.
        Live = "live",
        /// Survives a driver restart and can still be answered.
        Resumable = "resumable",
    }
}

open_enum! {
    /// Lifecycle state of a request. A reader that meets an unknown value
    /// treats the request as no longer answerable.
    pub enum RequestStatus {
        /// Waiting for an answer.
        Open = "open",
        /// Answered; see `resolution` and `resolved_by`.
        Resolved = "resolved",
        /// No longer answerable: the agent withdrew it (for example after an
        /// interrupt), the turn ended, or the driver process died.
        Expired = "expired",
    }
}

open_union! {
    /// The kind of a request and the fields that go with it.
    #[tag = "kind"]
    pub enum RequestBody {
        /// Permission to do something, answered by choosing an option.
        Permission = "permission" (PermissionRequest),
        /// Structured questions, answered with `answers`. Needs the
        /// `questions` capability.
        Question = "question" (QuestionRequest),
    }
}

/// Fields of a `permission` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PermissionRequest {
    /// What is being asked.
    pub permission: PermissionPrompt,
}

/// What a permission request asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PermissionPrompt {
    /// One line, for example ``Run `cargo test -p ac-store` ``.
    pub title: String,
    /// More detail when the driver gives it. Absent otherwise; the linked
    /// tool call item usually has the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The choices, from the driver, in display order. Clients render what
    /// they are given and do not assume every kind is present.
    pub options: Vec<PermissionOption>,
}

/// One choice in a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PermissionOption {
    /// Answer with this in `option_id`. Unique within the request.
    pub id: String,
    /// The button text.
    pub label: String,
    /// What choosing it means.
    pub kind: PermissionOptionKind,
}

open_enum! {
    /// What a permission option means.
    pub enum PermissionOptionKind {
        /// Allow this one time.
        AllowOnce = "allow_once",
        /// Allow for the rest of the session.
        AllowSession = "allow_session",
        /// Allow from now on, saved as a rule.
        AllowAlways = "allow_always",
        /// Refuse this one time.
        Deny = "deny",
        /// Refuse from now on, saved as a rule.
        DenyAlways = "deny_always",
    }
}

/// Fields of a `question` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionRequest {
    /// What is being asked.
    pub question: QuestionPrompt,
}

/// The questions in a question request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionPrompt {
    /// The questions, in order. Answer each by its `id`.
    pub questions: Vec<Question>,
}

/// One question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Question {
    /// Key for this question in `answers`. Unique within the request.
    pub id: String,
    /// A short label for the question, for example `Branch`, for a tab or a
    /// heading. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// The question.
    pub text: String,
    /// Choices. Absent for a free-text question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<QuestionOption>>,
    /// True when several options may be chosen.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub multi: bool,
    /// True when free text is accepted in addition to the options.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub allow_other: bool,
    /// True when the free-text answer is secret (a password or a key):
    /// clients mask the input and do not echo it.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub secret: bool,
}

/// One choice for a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionOption {
    /// Answer with this in `option_ids`. Unique within the question.
    pub id: String,
    /// The choice as shown.
    pub label: String,
    /// More detail. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

open_union! {
    /// How a request is answered. Used in `request/respond`,
    /// `Request.resolution` and the driver's `request/resolve`.
    ///
    /// A driver that receives a resolution type it does not know treats it
    /// as `declined`.
    #[tag = "type"]
    pub enum Resolution {
        /// Answers a `permission` request by choosing one of its options.
        Option = "option" (OptionResolution),
        /// Answers a `question` request.
        Answers = "answers" (AnswersResolution),
        /// The person dismissed the request without answering. Drivers treat
        /// it as a denial for a permission request and as "no answer" for a
        /// question.
        Declined = "declined" (DeclinedResolution),
    }
}

/// Fields of an `option` resolution: answers a permission request by choosing
/// one of its options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OptionResolution {
    /// The `id` of the chosen `PermissionOption`.
    pub option_id: String,
    /// A message for the agent, for example why it was denied. Absent when
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Fields of an `answers` resolution: answers a question request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnswersResolution {
    /// One answer per question, keyed by question `id`. A question left out
    /// was skipped.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub answers: BTreeMap<String, Answer>,
}

/// Fields of a `declined` resolution: the person dismissed the request
/// without answering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeclinedResolution {
    /// A message for the agent, for example why. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The answer to one question.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    /// The `id`s of the chosen options. At most one unless the question is
    /// `multi`. Empty when only `text` is given.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub option_ids: Vec<String>,
    /// Free text: the answer to a free-text question, or the "other" text
    /// when `allow_other` is set. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Who answered a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResolvedBy {
    /// The answering client's `client.name` from `initialize`, for example
    /// `agentcode.nvim`.
    pub client: String,
    /// The answering client's kind. Absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ClientKind>,
}
