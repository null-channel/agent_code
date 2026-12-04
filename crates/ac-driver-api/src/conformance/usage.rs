//! Usage rules: per-turn figures, nothing the server measures, nothing the
//! capabilities forbid.

use ac_protocol::model::{Capabilities, CostDetail, TokenUsage, Usage, UsageDetail};

use super::rules::Rule;

/// Tracks usage across a session to spot increments and running totals.
#[derive(Debug, Default)]
pub(super) struct UsageCheck {
    /// The latest usage seen in the running turn.
    last: Option<Usage>,
    /// Final output tokens and cost of each completed turn that reported
    /// them.
    outputs: Vec<f64>,
    costs: Vec<f64>,
    reported: bool,
}

fn token_fields(t: &TokenUsage) -> [(&'static str, Option<u64>); 5] {
    [
        ("input", t.input),
        ("output", t.output),
        ("cache_read", t.cache_read),
        ("cache_write", t.cache_write),
        ("reasoning", t.reasoning),
    ]
}

/// A series where every value is at least the sum of all before it, over
/// three or more turns, looks like running session totals.
fn looks_cumulative(v: &[f64]) -> bool {
    v.len() >= 3
        && v[0] > 0.0
        && (1..v.len()).all(|k| v[k] > v[k - 1] && v[k] >= v[..k].iter().sum::<f64>())
}

impl UsageCheck {
    pub(super) fn turn_started(&mut self) {
        self.last = None;
    }

    /// Checks one usage report (`final_` for `turn_completed.usage`).
    pub(super) fn check(
        &mut self,
        u: &Usage,
        caps: Option<&Capabilities>,
        final_: bool,
    ) -> Vec<(Rule, String)> {
        let what = if final_ {
            "turn_completed.usage"
        } else {
            "usage"
        };
        let mut out = usage_shape(u, caps, what, false);
        if let Some(prev) = &self.last {
            if let (Some(a), Some(b)) = (&prev.tokens, &u.tokens) {
                for ((name, before), (_, now)) in token_fields(a).into_iter().zip(token_fields(b)) {
                    if let (Some(before), Some(now)) = (before, now)
                        && now < before
                    {
                        out.push((
                            Rule::UsageNotPerTurn,
                            format!(
                                "`{what}` {name} tokens fell from {before} to {now} within a \
                                 turn; usage is the turn's running total, not increments"
                            ),
                        ));
                    }
                }
            }
            if let (Some(a), Some(b)) = (&prev.cost, &u.cost)
                && b.amount < a.amount
            {
                out.push((
                    Rule::UsageNotPerTurn,
                    format!("`{what}` cost fell within a turn; usage is a running total"),
                ));
            }
        }
        self.last = Some(u.clone());
        out
    }
}

/// The usage rules that hold for any one report, whatever came before:
/// nothing the server measures, nothing the capabilities forbid. `what`
/// names the report in messages. `names_its_model` is for a report made by
/// one model call of the driver's own (a title): it may name that model in
/// a single `models` entry whatever the `usage` capability says.
pub(super) fn usage_shape(
    u: &Usage,
    caps: Option<&Capabilities>,
    what: &str,
    names_its_model: bool,
) -> Vec<(Rule, String)> {
    let mut out = Vec::new();
    if u.duration_ms.is_some() || u.changes.is_some() {
        out.push((
            Rule::UsageServerFields,
            format!("`{what}` carries `duration_ms` or `changes`, which the server measures"),
        ));
    }
    if let Some(caps) = caps {
        let tokens_allowed = matches!(caps.usage, UsageDetail::PerTurn | UsageDetail::PerModel)
            || !caps.usage.is_known();
        if caps.usage == UsageDetail::None && (u.tokens.is_some() || u.context.is_some()) {
            out.push((
                Rule::Capability,
                format!("`{what}` reports usage with the `usage: none` capability"),
            ));
        } else if u.tokens.is_some() && !tokens_allowed {
            out.push((
                Rule::Capability,
                format!("`{what}` reports tokens with `usage: {}`", caps.usage),
            ));
        }
        let one_named = names_its_model && u.models.len() == 1 && u.tokens.is_some();
        if !u.models.is_empty() && caps.usage != UsageDetail::PerModel && !one_named {
            out.push((
                Rule::Capability,
                format!("`{what}` reports per-model usage without `usage: per_model`"),
            ));
        }
        let has_cost = u.cost.is_some() || u.models.iter().any(|m| m.cost.is_some());
        if has_cost && caps.cost == CostDetail::None {
            out.push((
                Rule::Capability,
                format!("`{what}` reports cost with `cost: none`"),
            ));
        }
    }
    out
}

impl UsageCheck {
    /// Records the turn's final usage; returns a message the first time the
    /// series of turns looks like running session totals.
    pub(super) fn turn_completed(&mut self, _caps: Option<&Capabilities>) -> Option<String> {
        let last = self.last.take()?;
        if let Some(out) = last.tokens.and_then(|t| t.output) {
            self.outputs.push(out as f64);
        }
        if let Some(c) = &last.cost {
            self.costs.push(c.amount);
        }
        if self.reported {
            return None;
        }
        let which = if looks_cumulative(&self.outputs) {
            "output tokens"
        } else if looks_cumulative(&self.costs) {
            "cost"
        } else {
            return None;
        };
        self.reported = true;
        Some(format!(
            "each turn's {which} are at least the sum of all earlier turns: these look like \
             running session totals, but usage must be per turn"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::looks_cumulative;

    #[test]
    fn spots_running_totals() {
        assert!(looks_cumulative(&[50.0, 100.0, 150.0]));
        assert!(!looks_cumulative(&[50.0, 50.0, 50.0]));
        assert!(!looks_cumulative(&[50.0, 100.0]));
        assert!(!looks_cumulative(&[10.0, 30.0, 35.0]));
    }
}
