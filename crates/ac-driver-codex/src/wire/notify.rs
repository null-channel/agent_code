//! Server notifications the driver acts on. Every other method is
//! [`Notification::Other`] and ignored.

use serde::Deserialize;
use serde_json::Value;

use super::client::{Turn, TurnError};
use super::items::{FileUpdateChange, ThreadItem};
use super::{RequestId, from_value};

/// A notification, by method.
#[derive(Debug, Clone)]
pub enum Notification {
    /// `turn/started`.
    TurnStarted {
        /// Thread.
        thread_id: String,
        /// The turn.
        turn: Turn,
    },
    /// `turn/completed`.
    TurnCompleted {
        /// Thread.
        thread_id: String,
        /// The turn, with its final status.
        turn: Turn,
    },
    /// `item/started`.
    ItemStarted(ItemEvent),
    /// `item/completed`.
    ItemCompleted(ItemEvent),
    /// `item/agentMessage/delta`, `item/plan/delta`,
    /// `item/reasoning/summaryTextDelta`,
    /// `item/commandExecution/outputDelta`.
    Delta(Delta),
    /// `item/reasoning/summaryPartAdded`.
    ReasoningPartAdded(TurnScoped),
    /// `item/fileChange/patchUpdated`.
    PatchUpdated {
        /// Where.
        at: TurnScoped,
        /// The changes so far.
        changes: Vec<FileUpdateChange>,
    },
    /// `item/mcpToolCall/progress`.
    McpProgress {
        /// Where.
        at: TurnScoped,
        /// The progress message.
        message: String,
    },
    /// `turn/plan/updated`.
    PlanUpdated {
        /// Thread and turn.
        thread_id: String,
        /// Turn.
        turn_id: String,
        /// The plan.
        plan: Vec<PlanStep>,
    },
    /// `thread/tokenUsage/updated`.
    TokenUsage(TokenUsageUpdated),
    /// `account/rateLimits/updated`.
    RateLimits(Value),
    /// `account/updated`.
    AccountUpdated {
        /// `apikey`, `chatgpt`, ... Absent when signed out.
        auth_mode: Option<String>,
    },
    /// `error`.
    Error {
        /// Thread.
        thread_id: String,
        /// Turn.
        turn_id: String,
        /// What went wrong.
        error: TurnError,
        /// Codex retries by itself.
        will_retry: bool,
    },
    /// `serverRequest/resolved`.
    RequestResolved {
        /// Thread.
        thread_id: String,
        /// The server request's id.
        request_id: RequestId,
    },
    /// `model/rerouted`.
    ModelRerouted {
        /// Thread.
        thread_id: String,
        /// Turn.
        turn_id: String,
        /// Requested model.
        from: String,
        /// Served model.
        to: String,
    },
    /// `thread/name/updated`.
    ThreadNameUpdated {
        /// Thread.
        thread_id: String,
        /// The new name; absent when it was cleared.
        name: Option<String>,
    },
    /// Anything else: ignored.
    Other(String),
}

/// `threadId` and `turnId` of a turn-scoped notification, with `itemId`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TurnScoped {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// Item.
    pub item_id: String,
}

/// `item/started` and `item/completed`.
#[derive(Debug, Clone)]
pub struct ItemEvent {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// The item.
    pub item: ThreadItem,
}

/// Which item field a delta streams into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeltaKind {
    /// Agent message (or proposed plan) text.
    Text,
    /// Reasoning summary text.
    ReasoningSummary,
    /// Command output.
    Output,
}

/// A streaming delta.
#[derive(Debug, Clone)]
pub struct Delta {
    /// Where.
    pub at: TurnScoped,
    /// Which field.
    pub kind: DeltaKind,
    /// The text.
    pub delta: String,
}

/// `TurnPlanStep`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanStep {
    /// The step.
    pub step: String,
    /// `pending`, `inProgress`, `completed`.
    pub status: String,
}

/// `thread/tokenUsage/updated`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenUsageUpdated {
    /// Thread.
    pub thread_id: String,
    /// Turn.
    pub turn_id: String,
    /// Totals.
    pub token_usage: ThreadTokenUsage,
}

/// `ThreadTokenUsage`: the thread's running total and the last model call.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadTokenUsage {
    /// Running totals for the whole thread.
    pub total: TokenBreakdown,
    /// The most recent model call.
    pub last: TokenBreakdown,
    /// The model's context window.
    pub model_context_window: Option<u64>,
}

/// `TokenUsageBreakdown`. `inputTokens` includes the cached ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenBreakdown {
    /// Input tokens, cached included.
    pub input_tokens: u64,
    /// Input tokens served from the cache.
    pub cached_input_tokens: u64,
    /// Input tokens written to the cache (not always reported).
    pub cache_write_input_tokens: Option<u64>,
    /// Output tokens, reasoning included.
    pub output_tokens: u64,
    /// Reasoning output tokens.
    pub reasoning_output_tokens: u64,
    /// Everything.
    pub total_tokens: u64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TurnEnvelope {
    thread_id: String,
    turn: Turn,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ItemEnvelope {
    thread_id: String,
    turn_id: String,
    item: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct DeltaEnvelope {
    #[serde(flatten)]
    at: TurnScoped,
    delta: String,
    changes: Vec<FileUpdateChange>,
    message: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct PlanEnvelope {
    thread_id: String,
    turn_id: String,
    plan: Vec<PlanStep>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ErrorEnvelope {
    thread_id: String,
    turn_id: String,
    error: TurnError,
    will_retry: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedEnvelope {
    #[serde(default)]
    thread_id: String,
    request_id: RequestId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NameEnvelope {
    thread_id: String,
    #[serde(default)]
    thread_name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ReroutedEnvelope {
    thread_id: String,
    turn_id: String,
    from_model: String,
    to_model: String,
}

impl Notification {
    /// Reads a notification. A known method with params that do not fit
    /// becomes [`Notification::Other`].
    pub fn parse(method: &str, params: Value) -> Self {
        let other = || Self::Other(method.to_owned());
        let delta = |kind: DeltaKind, params: Value| {
            from_value::<DeltaEnvelope>(params).map(|d| {
                Self::Delta(Delta {
                    at: d.at,
                    kind,
                    delta: d.delta,
                })
            })
        };
        let parsed = match method {
            "turn/started" | "turn/completed" => {
                from_value::<TurnEnvelope>(params).map(|t| match method {
                    "turn/started" => Self::TurnStarted {
                        thread_id: t.thread_id,
                        turn: t.turn,
                    },
                    _ => Self::TurnCompleted {
                        thread_id: t.thread_id,
                        turn: t.turn,
                    },
                })
            }
            "item/started" | "item/completed" => from_value::<ItemEnvelope>(params).and_then(|e| {
                let item = ThreadItem::from_value(e.item)?;
                let ev = ItemEvent {
                    thread_id: e.thread_id,
                    turn_id: e.turn_id,
                    item,
                };
                Some(if method == "item/started" {
                    Self::ItemStarted(ev)
                } else {
                    Self::ItemCompleted(ev)
                })
            }),
            "item/agentMessage/delta" | "item/plan/delta" => delta(DeltaKind::Text, params),
            "item/reasoning/summaryTextDelta" => delta(DeltaKind::ReasoningSummary, params),
            "item/commandExecution/outputDelta" => delta(DeltaKind::Output, params),
            "item/reasoning/summaryPartAdded" => {
                from_value::<TurnScoped>(params).map(Self::ReasoningPartAdded)
            }
            "item/fileChange/patchUpdated" => {
                from_value::<DeltaEnvelope>(params).map(|d| Self::PatchUpdated {
                    at: d.at,
                    changes: d.changes,
                })
            }
            "item/mcpToolCall/progress" => {
                from_value::<DeltaEnvelope>(params).map(|d| Self::McpProgress {
                    at: d.at,
                    message: d.message,
                })
            }
            "turn/plan/updated" => from_value::<PlanEnvelope>(params).map(|p| Self::PlanUpdated {
                thread_id: p.thread_id,
                turn_id: p.turn_id,
                plan: p.plan,
            }),
            "thread/tokenUsage/updated" => from_value(params).map(Self::TokenUsage),
            "account/rateLimits/updated" => params.get("rateLimits").cloned().map(Self::RateLimits),
            "account/updated" => Some(Self::AccountUpdated {
                auth_mode: params
                    .get("authMode")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "error" => from_value::<ErrorEnvelope>(params).map(|e| Self::Error {
                thread_id: e.thread_id,
                turn_id: e.turn_id,
                error: e.error,
                will_retry: e.will_retry,
            }),
            "serverRequest/resolved" => {
                from_value::<ResolvedEnvelope>(params).map(|r| Self::RequestResolved {
                    thread_id: r.thread_id,
                    request_id: r.request_id,
                })
            }
            "model/rerouted" => {
                from_value::<ReroutedEnvelope>(params).map(|r| Self::ModelRerouted {
                    thread_id: r.thread_id,
                    turn_id: r.turn_id,
                    from: r.from_model,
                    to: r.to_model,
                })
            }
            "thread/name/updated" => {
                from_value::<NameEnvelope>(params).map(|n| Self::ThreadNameUpdated {
                    thread_id: n.thread_id,
                    name: n.thread_name,
                })
            }
            _ => None,
        };
        parsed.unwrap_or_else(other)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn unknown_and_malformed_notifications_are_other() {
        assert!(matches!(
            Notification::parse("thread/realtime/sdp", json!({})),
            Notification::Other(_)
        ));
        assert!(matches!(
            Notification::parse("turn/plan/updated", json!("nonsense")),
            Notification::Other(_)
        ));
    }

    #[test]
    fn reads_thread_names() {
        let n = Notification::parse(
            "thread/name/updated",
            json!({"threadId": "t", "threadName": "Fix the build"}),
        );
        assert!(
            matches!(n, Notification::ThreadNameUpdated { ref thread_id, name: Some(ref s) }
            if thread_id == "t" && s == "Fix the build")
        );
        let n = Notification::parse("thread/name/updated", json!({"threadId": "t"}));
        assert!(matches!(
            n,
            Notification::ThreadNameUpdated { name: None, .. }
        ));
        // `threadId` is required.
        let n = Notification::parse("thread/name/updated", json!({"threadName": "x"}));
        assert!(matches!(n, Notification::Other(_)));
    }

    #[test]
    fn reads_token_usage() {
        let n = Notification::parse(
            "thread/tokenUsage/updated",
            json!({"threadId": "t", "turnId": "u", "tokenUsage": {
                "total": {"inputTokens": 10, "cachedInputTokens": 4, "outputTokens": 3,
                          "reasoningOutputTokens": 1, "totalTokens": 13},
                "last": {"inputTokens": 10, "cachedInputTokens": 4, "outputTokens": 3,
                         "reasoningOutputTokens": 1, "totalTokens": 13},
                "modelContextWindow": 1000}}),
        );
        let Notification::TokenUsage(u) = n else {
            panic!("not usage")
        };
        assert_eq!(u.token_usage.total.cached_input_tokens, 4);
        assert_eq!(u.token_usage.model_context_window, Some(1000));
    }
}
