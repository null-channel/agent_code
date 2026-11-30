//! Usage: local numbers about what agents consumed (metrics.md section 1).
//!
//! The same [`Usage`] type is used for a turn, a session total, a live
//! running total, a summary group and a driver's report. Any member a source
//! does not report is absent and is shown as a dash, never as zero.
//!
//! Drivers always report per-turn figures, in `usage` events and in
//! `turn_completed`. A driver whose harness reports only running session
//! totals subtracts the previous total itself (its `cost` capability is then
//! `cumulative`).
//!
//! Totals (a session's `usage`, a `usage/summary` group) are built from
//! per-turn rows, rewound turns included:
//!
//! - token counts, cost, durations, `tool_calls`, `changes.added` and
//!   `changes.removed` are sums over the rows that report them;
//! - `changes.files` is the sum of the per-turn counts, so a file touched in
//!   two turns counts twice;
//! - `context` is the latest row's value, not a sum;
//! - `billing` is the value the rows share, or `mixed` when they differ;
//! - a summed cost is `estimated` when any part of it is.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::open_enum;

/// What a turn, session or group consumed and produced.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    /// Token counts. Absent when none are reported.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub tokens: Option<TokenUsage>,
    /// What it cost. Absent when not available: neither reported nor
    /// estimable (shown as a dash).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    /// How the work is paid for. Absent when not known. In a total: the value
    /// every row shares, or `mixed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing: Option<Billing>,
    /// How full the model's context window is, at the end of the turn (or
    /// now, for live usage). In a total: the latest value, not a sum. Absent
    /// when not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUsage>,
    /// Wall-clock time in milliseconds. Absent when not measured. Measured by
    /// the server; drivers leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<Durations>,
    /// How many tool calls the agent made. Absent when not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<u64>,
    /// Files and lines changed between the checkpoints before and after.
    /// Absent when there are no checkpoints (not a git repository). Measured
    /// by the server; drivers leave it out. In a total, every member is a sum
    /// of per-turn values (a file changed in two turns counts twice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Changes>,
    /// The same numbers per model, for agents that use several models in one
    /// turn (capability `usage: per_model`). Empty otherwise.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub models: Vec<ModelUsage>,
}

/// Token counts in the model's own units. Each member is absent when not
/// reported.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TokenUsage {
    /// Input tokens read without the cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    /// Output tokens written, including reasoning tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    /// Input tokens served from the prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    /// Input tokens written to the prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    /// The part of `output` spent on reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
}

/// A cost figure with its provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cost {
    /// The amount in `currency` units, for example `0.0421`.
    pub amount: f64,
    /// ISO 4217 code. Always `USD` in version 1.
    pub currency: String,
    /// Where the figure came from.
    pub source: CostSource,
}

open_enum! {
    /// Where a cost figure came from (metrics.md section 1.2).
    pub enum CostSource {
        /// The agent or provider gave the figure.
        Reported = "reported",
        /// Tokens multiplied by list prices from the bundled model catalog.
        /// Never displayed as an exact charge.
        Estimated = "estimated",
    }
}

open_enum! {
    /// How the work is paid for.
    pub enum Billing {
        /// Pay per token (an API key).
        Metered = "metered",
        /// Included in a subscription; a cost is shown as "about $X at API
        /// prices".
        Subscription = "subscription",
        /// Not known.
        NotKnown = "unknown",
        /// Only in totals: the rows summed have different billing.
        Mixed = "mixed",
    }
}

/// How full the context window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContextUsage {
    /// Tokens in the context now.
    pub used: u64,
    /// The model's context window in tokens.
    pub size: u64,
}

/// Wall-clock time, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Durations {
    /// From start to end.
    pub total: u64,
    /// Time the agent was working: `total` minus `waiting`.
    pub working: u64,
    /// Time spent waiting for a person to answer requests.
    pub waiting: u64,
}

/// Changes between the checkpoints before and after.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Changes {
    /// Files changed.
    pub files: u64,
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
}

/// Usage attributed to one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelUsage {
    /// The model id as the agent reports it.
    pub model: String,
    /// Tokens for this model. Absent when not reported.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub tokens: Option<TokenUsage>,
    /// Cost for this model. Absent when not available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}
