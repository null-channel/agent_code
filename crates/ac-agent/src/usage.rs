//! Per-turn usage with per-model figures (metrics.md section 1.2).
//!
//! Each model request's cost is estimated from the catalog on its own,
//! since the size of each request is known here (so a long-context price
//! tier applies exactly when one request crossed it), and the estimates are
//! summed per model and for the turn. A model whose price is unknown for any
//! of its requests reports no cost, and then neither does the turn: an
//! estimate is never a partial sum shown as a whole. Costs are labelled
//! `estimated`.

use std::collections::BTreeMap;

use ac_protocol::model::{ContextUsage, Cost, CostSource, ModelUsage, TokenUsage, Usage};

fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    }
}

fn add_tokens(acc: &mut TokenUsage, u: &ac_llm::Usage) {
    acc.input = add(acc.input, u.input_tokens);
    acc.output = add(acc.output, u.output_tokens);
    acc.cache_read = add(acc.cache_read, u.cache_read_tokens);
    acc.cache_write = add(acc.cache_write, u.cache_write_tokens);
    acc.reasoning = add(acc.reasoning, u.reasoning_tokens);
}

fn sum_tokens(acc: &mut TokenUsage, t: &TokenUsage) {
    acc.input = add(acc.input, t.input);
    acc.output = add(acc.output, t.output);
    acc.cache_read = add(acc.cache_read, t.cache_read);
    acc.cache_write = add(acc.cache_write, t.cache_write);
    acc.reasoning = add(acc.reasoning, t.reasoning);
}

#[derive(Debug, Clone, Default)]
struct ModelAcc {
    tokens: TokenUsage,
    /// Sum of the estimates; `None` once any request had no estimate.
    cost: Option<f64>,
    requests: u32,
}

/// A turn's usage so far.
#[derive(Debug, Clone, Default)]
pub struct TurnUsage {
    models: BTreeMap<String, ModelAcc>,
    tool_calls: u64,
    context: Option<ContextUsage>,
}

impl TurnUsage {
    /// A turn with nothing used yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one model request: its tokens, its own cost estimate (`None`
    /// when unknown) and, for requests of the main conversation, the
    /// context window to report fill against.
    pub fn add_request(
        &mut self,
        model: &str,
        usage: &ac_llm::Usage,
        cost: Option<f64>,
        context_size: Option<u64>,
    ) {
        let acc = self.models.entry(model.to_owned()).or_default();
        add_tokens(&mut acc.tokens, usage);
        acc.cost = match (acc.requests, acc.cost, cost) {
            (0, _, c) => c,
            (_, Some(a), Some(c)) => Some(a + c),
            _ => None,
        };
        acc.requests += 1;
        if let (Some(size), Some(input)) = (context_size, usage.total_input_tokens()) {
            self.context = Some(ContextUsage {
                used: input + usage.output_tokens.unwrap_or(0),
                size,
            });
        }
    }

    /// Counts tool calls.
    pub fn add_tool_calls(&mut self, n: u64) {
        self.tool_calls += n;
    }

    fn cost(amount: f64) -> Cost {
        Cost {
            amount,
            currency: "USD".to_owned(),
            source: CostSource::Estimated,
        }
    }

    /// The usage to report: totals, the cost (when every model's is known),
    /// context fill, tool calls and the per-model figures.
    pub fn report(&self) -> Usage {
        let mut tokens = TokenUsage::default();
        let mut cost = Some(0.0);
        let mut models = Vec::new();
        for (model, acc) in &self.models {
            sum_tokens(&mut tokens, &acc.tokens);
            cost = match (cost, acc.cost) {
                (Some(a), Some(c)) => Some(a + c),
                _ => None,
            };
            models.push(ModelUsage {
                model: model.clone(),
                tokens: Some(acc.tokens),
                cost: acc.cost.map(Self::cost),
            });
        }
        let any = !self.models.is_empty();
        Usage {
            tokens: any.then_some(tokens),
            cost: if any { cost.map(Self::cost) } else { None },
            billing: None,
            context: self.context,
            duration_ms: None,
            tool_calls: Some(self.tool_calls),
            changes: None,
            models,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(input: u64, output: u64) -> ac_llm::Usage {
        ac_llm::Usage {
            input_tokens: Some(input),
            output_tokens: Some(output),
            cache_read_tokens: Some(10),
            ..Default::default()
        }
    }

    #[test]
    fn sums_per_model_and_overall() {
        let mut t = TurnUsage::new();
        t.add_request("p/a", &u(100, 10), Some(0.5), Some(1000));
        t.add_request("p/a", &u(200, 20), Some(0.25), Some(1000));
        t.add_request("p/b", &u(1, 1), Some(0.125), None);
        t.add_tool_calls(3);
        let r = t.report();
        let tokens = r.tokens.unwrap();
        assert_eq!(tokens.input, Some(301));
        assert_eq!(tokens.output, Some(31));
        assert_eq!(tokens.cache_read, Some(30));
        assert_eq!(tokens.cache_write, None);
        assert_eq!(r.cost.unwrap().amount, 0.875);
        assert_eq!(r.models.len(), 2);
        assert_eq!(r.models[0].cost.as_ref().unwrap().amount, 0.75);
        assert_eq!(
            r.models[0].cost.as_ref().unwrap().source,
            CostSource::Estimated
        );
        assert_eq!(r.tool_calls, Some(3));
        assert_eq!(
            r.context,
            Some(ContextUsage {
                used: 230,
                size: 1000
            })
        );
    }

    #[test]
    fn an_unknown_price_means_no_cost() {
        let mut t = TurnUsage::new();
        t.add_request("p/a", &u(1, 1), Some(0.5), None);
        t.add_request("p/a", &u(1, 1), None, None);
        t.add_request("p/b", &u(1, 1), Some(0.5), None);
        let r = t.report();
        assert!(r.cost.is_none());
        assert!(r.models[0].cost.is_none());
        assert!(r.models[1].cost.is_some());
        assert!(TurnUsage::new().report().cost.is_none());
    }
}
