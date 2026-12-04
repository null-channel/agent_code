//! The six numbers of metrics.md section 1.1, as text for people.

use ac_protocol::model::{Billing, ContextUsage, Cost, CostSource, Durations, TokenUsage, Usage};
use serde::{Deserialize, Serialize};

use super::numbers::{DASH, compact, compact_opt, count, duration, money, percent, plural};

/// The six numbers' names, exactly as every client shows them.
pub mod labels {
    /// Tokens read and written.
    pub const TOKENS: &str = "Tokens in / out";
    /// What it cost.
    pub const COST: &str = "Cost";
    /// How long it took.
    pub const TIME: &str = "Time";
    /// Prompts sent and actions taken.
    pub const TURNS: &str = "Turns and tool calls";
    /// Files and lines changed.
    pub const CHANGES: &str = "Changes";
    /// How full the context window is.
    pub const CONTEXT: &str = "Context";
}

/// Where a shown cost figure came from, in words.
pub mod cost_labels {
    /// The agent or provider gave the figure.
    pub const REPORTED: &str = "reported";
    /// Tokens times list prices.
    pub const ESTIMATED: &str = "estimated";
    /// Neither reported nor estimable.
    pub const NOT_AVAILABLE: &str = "not available";
    /// The agent runs on a subscription.
    pub const SUBSCRIPTION: &str = "included in subscription";
    /// A total over rows with different billing.
    pub const MIXED: &str = "mixed billing";
}

/// Sentences a total shows where its non-summed members matter.
pub mod notes {
    /// Under a context figure in a total.
    pub const CONTEXT: &str = "Context is the latest value, not a sum.";
    /// Under a files-changed figure in a total.
    pub const FILES: &str = "Files changed counts a file once for each turn that touched it.";
    /// Next to a `mixed` billing total.
    pub const MIXED: &str = "Billing differs between the turns in this total.";
}

/// A cost, ready to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostView {
    /// The figure alone: `$0.0421`, `about $0.0421`, or a dash.
    pub amount: String,
    /// Where it came from: one of [`cost_labels`].
    pub label: String,
    /// The full wording: `$0.0421`, `about $0.0421 (estimated)`,
    /// `about $0.0421 at API prices (included in subscription)`, a dash.
    /// The figure comes first, so a narrow column cuts the words, not it.
    pub text: String,
}

fn amount_text(c: &Cost) -> String {
    let s = money(c.amount);
    if c.currency == "USD" || s == DASH {
        s
    } else {
        format!("{} {}", c.currency, s.replacen('$', "", 1))
    }
}

/// Formats a cost with its label. An estimate, and any amount under
/// subscription or mixed billing, is always prefixed with `about`.
pub fn cost_view(cost: Option<&Cost>, billing: Option<&Billing>) -> CostView {
    let about = |c: &Cost| format!("about {}", amount_text(c));
    let view = |amount: String, label: &str, text: String| CostView {
        amount,
        label: label.to_owned(),
        text,
    };
    match (billing, cost) {
        (Some(Billing::Subscription), Some(c)) => view(
            about(c),
            cost_labels::SUBSCRIPTION,
            format!("{} at API prices (included in subscription)", about(c)),
        ),
        (Some(Billing::Subscription), None) => view(
            DASH.to_owned(),
            cost_labels::SUBSCRIPTION,
            cost_labels::SUBSCRIPTION.to_owned(),
        ),
        (_, None) => view(DASH.to_owned(), cost_labels::NOT_AVAILABLE, DASH.to_owned()),
        (Some(Billing::Mixed), Some(c)) => view(
            about(c),
            cost_labels::MIXED,
            format!("{} (mixed billing)", about(c)),
        ),
        (_, Some(c)) if c.source == CostSource::Reported => {
            view(amount_text(c), cost_labels::REPORTED, amount_text(c))
        }
        (_, Some(c)) => view(
            about(c),
            cost_labels::ESTIMATED,
            format!("{} (estimated)", about(c)),
        ),
    }
}

/// `18k in / 2.2k out, 150k cache read, 0 cache write`; cache parts only
/// when reported; a dash when no tokens are reported.
pub fn tokens_text(t: Option<&TokenUsage>) -> String {
    let Some(t) = t else {
        return DASH.to_owned();
    };
    let mut s = format!(
        "{} in / {} out",
        compact_opt(t.input),
        compact_opt(t.output)
    );
    if let Some(n) = t.cache_read {
        s.push_str(&format!(", {} cache read", compact(n)));
    }
    if let Some(n) = t.cache_write {
        s.push_str(&format!(", {} cache write", compact(n)));
    }
    s
}

/// `1m 21s (1m 1s working, 20s waiting)`, or a dash.
pub fn time_text(d: Option<&Durations>) -> String {
    match d {
        Some(d) => format!(
            "{} ({} working, {} waiting)",
            duration(d.total),
            duration(d.working),
            duration(d.waiting)
        ),
        None => DASH.to_owned(),
    }
}

/// `3 turns, 14 tool calls`; `14 tool calls` without a turn count;
/// `3 turns, — tool calls` when tool calls are not counted; a dash when
/// neither is known.
pub fn turns_text(turns: Option<u64>, tool_calls: Option<u64>) -> String {
    let calls = tool_calls.map(|n| plural(n, "tool call", "tool calls"));
    match (turns, calls) {
        (Some(t), Some(c)) => format!("{}, {c}", plural(t, "turn", "turns")),
        (Some(t), None) => format!("{}, {DASH} tool calls", plural(t, "turn", "turns")),
        (None, Some(c)) => c,
        (None, None) => DASH.to_owned(),
    }
}

/// `3 files, +41 -12`, or a dash when there are no checkpoints.
pub fn changes_text(c: Option<&ac_protocol::model::Changes>) -> String {
    match c {
        Some(c) => format!(
            "{}, +{} -{}",
            plural(c.files, "file", "files"),
            count(c.added),
            count(c.removed)
        ),
        None => DASH.to_owned(),
    }
}

/// `5% of 1M`, or a dash.
pub fn context_text(c: Option<&ContextUsage>) -> String {
    match c {
        Some(c) if c.size > 0 => format!("{} of {}", percent(c.used, c.size), compact(c.size)),
        _ => DASH.to_owned(),
    }
}

/// The six numbers as text, keyed like `format-vectors.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageView {
    /// [`labels::TOKENS`].
    pub tokens: String,
    /// [`labels::COST`]: the cost's full wording.
    pub cost: String,
    /// [`labels::TIME`].
    pub time: String,
    /// [`labels::TURNS`].
    pub turns: String,
    /// [`labels::CHANGES`].
    pub changes: String,
    /// [`labels::CONTEXT`].
    pub context: String,
}

impl UsageView {
    /// Formats `usage`. `turns` is the number of turns for a total, `None`
    /// for a single turn.
    pub fn new(usage: &Usage, turns: Option<u64>) -> Self {
        Self {
            tokens: tokens_text(usage.tokens.as_ref()),
            cost: cost_view(usage.cost.as_ref(), usage.billing.as_ref()).text,
            time: time_text(usage.duration_ms.as_ref()),
            turns: turns_text(turns, usage.tool_calls),
            changes: changes_text(usage.changes.as_ref()),
            context: context_text(usage.context.as_ref()),
        }
    }

    /// `(label, text)` pairs in the order of metrics.md.
    pub fn rows(&self) -> [(&'static str, &str); 6] {
        [
            (labels::TOKENS, &self.tokens),
            (labels::COST, &self.cost),
            (labels::TIME, &self.time),
            (labels::TURNS, &self.turns),
            (labels::CHANGES, &self.changes),
            (labels::CONTEXT, &self.context),
        ]
    }
}
