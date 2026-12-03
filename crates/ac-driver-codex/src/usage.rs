//! Per-turn usage from Codex's thread totals.
//!
//! `thread/tokenUsage/updated` carries the thread's running `total` and the
//! `last` model call. A turn's usage is the total now minus the total when
//! the turn started. For a fresh thread that starting total is zero; after
//! a resume or fork the driver has not seen one yet, so the first update in
//! a turn sets it to `total - last` (the update follows the turn's first
//! model call).
//!
//! Codex's `inputTokens` include the cached ones; [`TokenUsage::input`] is
//! the uncached part.

use ac_protocol::model::{Billing, ContextUsage, TokenUsage, Usage};

use crate::wire::notify::{ThreadTokenUsage, TokenBreakdown};

/// Tracks thread totals and turns them into per-turn usage.
#[derive(Debug, Clone, Default)]
pub struct UsageTracker {
    last_total: Option<TokenBreakdown>,
    baseline: Option<TokenBreakdown>,
    current: Option<Usage>,
    billing: Option<Billing>,
}

fn minus(a: &TokenBreakdown, b: &TokenBreakdown) -> TokenBreakdown {
    TokenBreakdown {
        input_tokens: a.input_tokens.saturating_sub(b.input_tokens),
        cached_input_tokens: a.cached_input_tokens.saturating_sub(b.cached_input_tokens),
        cache_write_input_tokens: match (a.cache_write_input_tokens, b.cache_write_input_tokens) {
            (Some(x), Some(y)) => Some(x.saturating_sub(y)),
            (Some(x), None) => Some(x),
            _ => None,
        },
        output_tokens: a.output_tokens.saturating_sub(b.output_tokens),
        reasoning_output_tokens: a
            .reasoning_output_tokens
            .saturating_sub(b.reasoning_output_tokens),
        total_tokens: a.total_tokens.saturating_sub(b.total_tokens),
    }
}

impl UsageTracker {
    /// A tracker for a thread that starts empty (`thread/start`).
    pub fn fresh() -> Self {
        Self {
            last_total: Some(TokenBreakdown::default()),
            ..Self::default()
        }
    }

    /// A tracker for a thread with history the driver has not seen
    /// (`thread/resume`, a fork).
    pub fn resumed() -> Self {
        Self::default()
    }

    /// Sets the billing reported with every usage.
    pub fn set_billing(&mut self, billing: Option<Billing>) {
        self.billing = billing;
    }

    /// A turn started: its usage counts from the latest known total.
    pub fn turn_started(&mut self) {
        self.baseline = self.last_total;
        self.current = None;
    }

    /// Takes an update. Returns the turn's usage so far when a turn runs
    /// (`in_turn`); between turns it only moves the baseline.
    pub fn update(&mut self, u: &ThreadTokenUsage, in_turn: bool) -> Option<Usage> {
        if !in_turn {
            self.last_total = Some(u.total);
            return None;
        }
        let base = match self.baseline {
            Some(b) => b,
            None => minus(&u.total, &u.last),
        };
        self.baseline = Some(base);
        self.last_total = Some(u.total);
        let d = minus(&u.total, &base);
        let usage = Usage {
            tokens: Some(TokenUsage {
                input: Some(d.input_tokens.saturating_sub(d.cached_input_tokens)),
                output: Some(d.output_tokens),
                cache_read: Some(d.cached_input_tokens),
                cache_write: d.cache_write_input_tokens,
                reasoning: Some(d.reasoning_output_tokens),
            }),
            billing: self.billing.clone(),
            context: u.model_context_window.map(|size| ContextUsage {
                used: u.last.total_tokens,
                size,
            }),
            ..Usage::default()
        };
        self.current = Some(usage.clone());
        Some(usage)
    }

    /// The turn ended: its final usage, `None` when Codex reported none.
    pub fn turn_completed(&mut self) -> Option<Usage> {
        self.baseline = None;
        self.current.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tu(total: (u64, u64, u64), last: (u64, u64, u64)) -> ThreadTokenUsage {
        let b = |(i, c, o): (u64, u64, u64)| TokenBreakdown {
            input_tokens: i,
            cached_input_tokens: c,
            output_tokens: o,
            total_tokens: i + o,
            ..TokenBreakdown::default()
        };
        ThreadTokenUsage {
            total: b(total),
            last: b(last),
            model_context_window: Some(1000),
        }
    }

    #[test]
    fn subtracts_thread_totals() {
        let mut t = UsageTracker::fresh();
        t.turn_started();
        t.update(&tu((100, 0, 10), (100, 0, 10)), true);
        let u1 = t.turn_completed().unwrap().tokens.unwrap();
        assert_eq!((u1.input, u1.output), (Some(100), Some(10)));
        t.turn_started();
        t.update(&tu((250, 80, 30), (150, 80, 20)), true);
        let u2 = t.update(&tu((400, 160, 45), (150, 80, 15)), true).unwrap();
        let tok = u2.tokens.unwrap();
        // 300 input of which 160 cached; 35 output.
        assert_eq!(tok.input, Some(140));
        assert_eq!(tok.cache_read, Some(160));
        assert_eq!(tok.output, Some(35));
        assert_eq!(u2.context.map(|c| c.used), Some(165));
    }

    #[test]
    fn a_resumed_thread_counts_from_the_first_call() {
        let mut t = UsageTracker::resumed();
        t.turn_started();
        let u = t.update(&tu((5000, 0, 500), (300, 0, 20)), true).unwrap();
        assert_eq!(u.tokens.unwrap().output, Some(20));
    }
}
