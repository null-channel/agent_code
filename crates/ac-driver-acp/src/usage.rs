//! Per-turn usage from what ACP reports.
//!
//! Standard ACP sends `usage_update` with the context window fill
//! (`used`/`size`) and, optionally, the session's cumulative cost. The
//! driver reports per-turn figures: the context as last seen, and the cost
//! of the turn as the cumulative cost minus the cumulative cost when the
//! previous turn ended (so a cost reported between turns is attributed to the
//! next turn). A resumed session has no baseline until its first turn ends,
//! so its first turn reports no cost.
//!
//! Extension: an agent may add per-turn token counts under
//! `_meta.agentcode.usage` of a `usage_update` (or of the `session/prompt`
//! response): an object with any of `input`, `output`, `cache_read`,
//! `cache_write` and `reasoning`, the running totals for the current turn.
//! See the README.

use ac_protocol::model::{
    Capabilities, ContextUsage, Cost, CostDetail, CostSource, TokenUsage, Usage, UsageDetail,
};
use agent_client_protocol::v1::schema as acp;
use serde_json::{Map, Value};

/// The `_meta` key agentcode reads.
pub const META_KEY: &str = "agentcode";

/// Per-turn token counts from `_meta.agentcode.usage`, when present and
/// well-formed.
pub fn meta_tokens(meta: Option<&Map<String, Value>>) -> Option<TokenUsage> {
    let usage = meta?.get(META_KEY)?.get("usage")?;
    let t: TokenUsage = serde_json::from_value(usage.clone()).ok()?;
    (t != TokenUsage::default()).then_some(t)
}

/// True when an `initialize` response opts in to per-turn tokens with
/// `_meta.agentcode.usage = "per_turn"` (on the response or on its
/// `agentCapabilities`).
pub fn declares_per_turn(init: &acp::InitializeResponse) -> bool {
    [init.meta.as_ref(), init.agent_capabilities.meta.as_ref()]
        .into_iter()
        .flatten()
        .any(|m| {
            m.get(META_KEY)
                .and_then(|a| a.get("usage"))
                .and_then(Value::as_str)
                == Some("per_turn")
        })
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UsageTracker {
    context: Option<ContextUsage>,
    /// The session's cumulative cost in USD, as last reported.
    cost_total: Option<f64>,
    /// The cumulative cost when the previous turn ended.
    baseline: Option<f64>,
    /// This turn's token counts from `_meta`.
    tokens: Option<TokenUsage>,
    /// The highest cost reported this turn, so it never falls.
    turn_cost: Option<f64>,
}

impl UsageTracker {
    /// A tracker for a new session (cost starts at zero) or a resumed one
    /// (cost baseline unknown).
    pub fn new(fresh: bool) -> Self {
        Self {
            baseline: fresh.then_some(0.0),
            ..Self::default()
        }
    }

    /// Records a `usage_update`. Token counts are kept only during a turn.
    pub fn update(&mut self, u: &acp::UsageUpdate, in_turn: bool) {
        self.context = Some(ContextUsage {
            used: u.used,
            size: u.size,
        });
        if let Some(c) = &u.cost
            && c.currency.eq_ignore_ascii_case("USD")
            && c.amount.is_finite()
        {
            self.cost_total = Some(c.amount);
        }
        if in_turn && let Some(t) = meta_tokens(u.meta.as_ref()) {
            self.tokens = Some(t);
        }
    }

    /// Records the final token counts of a turn.
    pub fn set_tokens(&mut self, t: TokenUsage) {
        self.tokens = Some(t);
    }

    pub fn turn_started(&mut self) {
        self.tokens = None;
        self.turn_cost = None;
    }

    pub fn turn_ended(&mut self) {
        if let Some(c) = self.cost_total {
            self.baseline = Some(c);
        }
        self.tokens = None;
        self.turn_cost = None;
    }

    /// The running per-turn usage, limited to what the capabilities declare.
    /// `None` when nothing is known.
    pub fn current(&mut self, caps: &Capabilities) -> Option<Usage> {
        let mut u = Usage::default();
        if caps.usage != UsageDetail::None {
            u.context = self.context;
        }
        if matches!(caps.usage, UsageDetail::PerTurn | UsageDetail::PerModel) {
            u.tokens = self.tokens;
        }
        if caps.cost != CostDetail::None
            && let (Some(total), Some(base)) = (self.cost_total, self.baseline)
        {
            let amount = (total - base).max(0.0).max(self.turn_cost.unwrap_or(0.0));
            self.turn_cost = Some(amount);
            u.cost = Some(Cost {
                amount,
                currency: "USD".into(),
                source: CostSource::Reported,
            });
        }
        (u != Usage::default()).then_some(u)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn caps() -> Capabilities {
        Capabilities {
            usage: UsageDetail::ContextOnly,
            cost: CostDetail::Cumulative,
            ..Capabilities::default()
        }
    }

    fn update(v: Value) -> acp::UsageUpdate {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn cost_is_per_turn_by_subtraction() {
        let mut t = UsageTracker::new(true);
        t.turn_started();
        t.update(
            &update(json!({"used": 10, "size": 100, "cost": {"amount": 0.5, "currency": "USD"}})),
            true,
        );
        let u = t.current(&caps()).unwrap();
        assert_eq!(u.cost.unwrap().amount, 0.5);
        assert_eq!(u.context.unwrap().used, 10);
        assert!(u.tokens.is_none());
        t.turn_ended();
        // Reported between turns: goes to the next turn.
        t.update(
            &update(json!({"used": 20, "size": 100, "cost": {"amount": 0.75, "currency": "USD"}})),
            false,
        );
        t.turn_started();
        t.update(
            &update(json!({"used": 30, "size": 100, "cost": {"amount": 1.0, "currency": "USD"}})),
            true,
        );
        let u = t.current(&caps()).unwrap();
        assert_eq!(u.cost.unwrap().amount, 0.5);
    }

    #[test]
    fn a_resumed_session_has_no_cost_until_a_turn_ends() {
        let mut t = UsageTracker::new(false);
        t.turn_started();
        t.update(
            &update(json!({"used": 1, "size": 2, "cost": {"amount": 3.0, "currency": "USD"}})),
            true,
        );
        assert!(t.current(&caps()).unwrap().cost.is_none());
        t.turn_ended();
        t.turn_started();
        t.update(
            &update(json!({"used": 1, "size": 2, "cost": {"amount": 3.5, "currency": "USD"}})),
            true,
        );
        assert_eq!(t.current(&caps()).unwrap().cost.unwrap().amount, 0.5);
    }

    #[test]
    fn tokens_come_from_meta_and_need_the_capability() {
        let mut t = UsageTracker::new(true);
        t.turn_started();
        t.update(
            &update(json!({"used": 1, "size": 2, "_meta": {"agentcode": {"usage": {"input": 5, "output": 7}}}})),
            true,
        );
        assert!(t.current(&caps()).unwrap().tokens.is_none());
        let per_turn = Capabilities {
            usage: UsageDetail::PerTurn,
            ..caps()
        };
        let tokens = t.current(&per_turn).unwrap().tokens.unwrap();
        assert_eq!((tokens.input, tokens.output), (Some(5), Some(7)));
    }

    #[test]
    fn other_currencies_are_dropped() {
        let mut t = UsageTracker::new(true);
        t.update(
            &update(json!({"used": 1, "size": 2, "cost": {"amount": 3.0, "currency": "EUR"}})),
            true,
        );
        assert!(t.current(&caps()).unwrap().cost.is_none());
    }
}
