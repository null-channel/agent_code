//! [`UsageTotals`]: how usage rows add up (metrics.md section 1.3).

use std::collections::BTreeMap;

use ac_protocol::Timestamp;
use ac_protocol::model::{
    Billing, Changes, ContextUsage, Cost, CostSource, Durations, ModelUsage, TokenUsage, Usage,
};

/// Adds up [`Usage`] values the way every total in agentcode is formed.
///
/// The store uses it for session totals and `usage/summary` groups; it is
/// public so a session actor can compute the same totals in memory (for
/// example for a `session.updated` event committed in the same batch as the
/// usage row) and get exactly what the store will compute.
///
/// Rules:
///
/// - token counts, cost, durations, `tool_calls` and all `changes` members
///   are sums over the values that report them; a member no value reports
///   stays absent (a dash, never zero);
/// - `changes.files` is a sum of per-turn counts, so a file touched in two
///   turns counts twice;
/// - `context` is the value with the latest `started_at` (ties: the one
///   added last), not a sum;
/// - `billing` ignores values that are absent or `unknown`: it is the one
///   known value when exactly one occurs, `mixed` when two different known
///   values occur (or a summed value was already `mixed`), and otherwise
///   `unknown` when some value reported `unknown`, else absent. A value this
///   version does not recognise counts as known;
/// - a summed cost is `estimated` when any part is not `reported`;
/// - `models` are totalled per model id with the same rules.
#[derive(Debug, Clone, Default)]
pub struct UsageTotals {
    tokens: Option<TokenUsage>,
    cost: Option<Cost>,
    billing: Option<Billing>,
    context: Option<(Timestamp, ContextUsage)>,
    durations: Option<Durations>,
    tool_calls: Option<u64>,
    changes: Option<Changes>,
    models: BTreeMap<String, (Option<TokenUsage>, Option<Cost>)>,
}

impl UsageTotals {
    /// An empty total.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one turn's (or background call's) usage, which started at
    /// `started_at`.
    pub fn add(&mut self, u: &Usage, started_at: Timestamp) {
        add_tokens(&mut self.tokens, u.tokens.as_ref());
        add_cost(&mut self.cost, u.cost.as_ref());
        if let Some(b) = &u.billing {
            self.billing = Some(match self.billing.take() {
                None => b.clone(),
                // `unknown` gives way to any known value and never makes a
                // total mixed.
                Some(prev) if *b == Billing::NotKnown => prev,
                Some(Billing::NotKnown) => b.clone(),
                Some(prev) if prev == *b => prev,
                Some(_) => Billing::Mixed,
            });
        }
        if let Some(c) = u.context
            && self.context.is_none_or(|(at, _)| started_at >= at)
        {
            self.context = Some((started_at, c));
        }
        if let Some(d) = u.duration_ms {
            let acc = self.durations.get_or_insert_with(Durations::default);
            acc.total = acc.total.saturating_add(d.total);
            acc.working = acc.working.saturating_add(d.working);
            acc.waiting = acc.waiting.saturating_add(d.waiting);
        }
        if let Some(n) = u.tool_calls {
            self.tool_calls = Some(self.tool_calls.unwrap_or(0).saturating_add(n));
        }
        if let Some(c) = u.changes {
            let acc = self.changes.get_or_insert_with(Changes::default);
            acc.files = acc.files.saturating_add(c.files);
            acc.added = acc.added.saturating_add(c.added);
            acc.removed = acc.removed.saturating_add(c.removed);
        }
        for m in &u.models {
            let entry = self.models.entry(m.model.clone()).or_default();
            add_tokens(&mut entry.0, m.tokens.as_ref());
            add_cost(&mut entry.1, m.cost.as_ref());
        }
    }

    /// The total so far.
    pub fn total(&self) -> Usage {
        Usage {
            tokens: self.tokens,
            cost: self.cost.clone(),
            billing: self.billing.clone(),
            context: self.context.map(|(_, c)| c),
            duration_ms: self.durations,
            tool_calls: self.tool_calls,
            changes: self.changes,
            models: self
                .models
                .iter()
                .map(|(model, (tokens, cost))| ModelUsage {
                    model: model.clone(),
                    tokens: *tokens,
                    cost: cost.clone(),
                })
                .collect(),
        }
    }
}

fn add_opt(acc: &mut Option<u64>, v: Option<u64>) {
    if let Some(v) = v {
        *acc = Some(acc.unwrap_or(0).saturating_add(v));
    }
}

fn add_tokens(acc: &mut Option<TokenUsage>, t: Option<&TokenUsage>) {
    let Some(t) = t else { return };
    let a = acc.get_or_insert_with(TokenUsage::default);
    add_opt(&mut a.input, t.input);
    add_opt(&mut a.output, t.output);
    add_opt(&mut a.cache_read, t.cache_read);
    add_opt(&mut a.cache_write, t.cache_write);
    add_opt(&mut a.reasoning, t.reasoning);
}

fn add_cost(acc: &mut Option<Cost>, c: Option<&Cost>) {
    let Some(c) = c else { return };
    match acc {
        None => *acc = Some(c.clone()),
        Some(a) => {
            a.amount += c.amount;
            // Equal sources stay; any mix (reported with estimated, or with a
            // source this version does not know) is an estimate.
            if a.source != c.source {
                a.source = CostSource::Estimated;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_unix_millis(ms).unwrap()
    }

    #[test]
    fn non_summed_members() {
        let mut t = UsageTotals::new();
        let a = Usage {
            billing: Some(Billing::Metered),
            context: Some(ContextUsage {
                used: 10,
                size: 100,
            }),
            cost: Some(Cost {
                amount: 1.0,
                currency: "USD".into(),
                source: CostSource::Reported,
            }),
            ..Usage::default()
        };
        let b = Usage {
            billing: Some(Billing::Subscription),
            context: Some(ContextUsage {
                used: 20,
                size: 100,
            }),
            cost: Some(Cost {
                amount: 0.5,
                currency: "USD".into(),
                source: CostSource::Estimated,
            }),
            ..Usage::default()
        };
        t.add(&b, ts(2));
        t.add(&a, ts(1));
        let u = t.total();
        assert_eq!(u.billing, Some(Billing::Mixed));
        assert_eq!(
            u.context,
            Some(ContextUsage {
                used: 20,
                size: 100
            })
        );
        let cost = u.cost.unwrap();
        assert!((cost.amount - 1.5).abs() < 1e-9);
        assert_eq!(cost.source, CostSource::Estimated);
        assert_eq!(u.tokens, None);
    }

    fn billing_total(values: &[Option<Billing>]) -> Option<Billing> {
        let mut t = UsageTotals::new();
        for (i, b) in values.iter().enumerate() {
            let u = Usage {
                billing: b.clone(),
                ..Usage::default()
            };
            t.add(&u, ts(i64::try_from(i).unwrap()));
        }
        t.total().billing
    }

    #[test]
    fn billing_ignores_unknown_and_absent() {
        use Billing::{Metered, Mixed, NotKnown, Subscription};
        assert_eq!(billing_total(&[]), None);
        assert_eq!(billing_total(&[None, None]), None);
        assert_eq!(billing_total(&[None, Some(NotKnown)]), Some(NotKnown));
        assert_eq!(
            billing_total(&[Some(NotKnown), Some(NotKnown)]),
            Some(NotKnown)
        );
        // One known value, in any position among unknown and absent ones.
        for values in [
            vec![Some(NotKnown), Some(Metered)],
            vec![Some(Metered), Some(NotKnown)],
            vec![None, Some(Metered), Some(NotKnown), None, Some(Metered)],
        ] {
            assert_eq!(billing_total(&values), Some(Metered), "{values:?}");
        }
        // Two different known values.
        assert_eq!(
            billing_total(&[Some(Metered), Some(NotKnown), Some(Subscription)]),
            Some(Mixed)
        );
        assert_eq!(
            billing_total(&[Some(Subscription), Some(Metered), Some(NotKnown)]),
            Some(Mixed)
        );
        // A total of totals that was already mixed stays mixed.
        assert_eq!(billing_total(&[Some(Mixed), Some(NotKnown)]), Some(Mixed));
        assert_eq!(billing_total(&[Some(Metered), Some(Mixed)]), Some(Mixed));
        // A value this version does not know is a value, not `unknown`.
        let future = Billing::Unknown("prepaid".into());
        assert_eq!(
            billing_total(&[Some(NotKnown), Some(future.clone())]),
            Some(future.clone())
        );
        assert_eq!(billing_total(&[Some(Metered), Some(future)]), Some(Mixed));
    }
}
