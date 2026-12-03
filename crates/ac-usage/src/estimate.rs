//! Cost estimates from the bundled model catalog (metrics.md section 1.2).
//!
//! An estimate is tokens multiplied by list prices. It is made only when the
//! model resolves to exactly one catalog entry with the prices the token
//! counts need; otherwise there is no estimate and the cost is "not
//! available". Nothing here guesses a price or a model.

use std::sync::Arc;

use ac_llm::Catalog;
use ac_protocol::model::{Cost, CostSource, TokenUsage, Usage};

/// The currency of every estimate (the catalog's prices are in US dollars).
pub const USD: &str = "USD";

/// Resolves a model name an agent reported to a catalog key
/// (`vendor/model`).
///
/// 1. An exact key (`anthropic/claude-opus-5-5`) is used as it is.
/// 2. When the name has a prefix that is one of the catalog's vendors but the
///    key is not in the catalog, the model is unknown: there is no fallback
///    to another vendor's entry.
/// 3. Otherwise the bare id (the name itself, or the part after the first
///    `/`, which strips a provider name such as `work/claude-opus-5-5`) must
///    match the id of exactly one entry across all vendors. Several matches,
///    or none, resolve to nothing.
///
/// Matching is exact and case-sensitive: `claude-opus-5-5-20261101` does not
/// match `claude-opus-5-5`.
pub fn resolve_model<'c>(catalog: &'c Catalog, name: &str) -> Option<&'c str> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some((key, _)) = catalog.models.get_key_value(name) {
        return Some(key.as_str());
    }
    let bare = match name.split_once('/') {
        Some((prefix, rest)) => {
            let vendor_prefix = format!("{prefix}/");
            if catalog.models.keys().any(|k| k.starts_with(&vendor_prefix)) {
                return None;
            }
            rest
        }
        None => name,
    };
    if bare.is_empty() {
        return None;
    }
    let mut found = catalog
        .models
        .keys()
        .filter(|k| k.split_once('/').is_some_and(|(_, id)| id == bare));
    let first = found.next()?;
    match found.next() {
        Some(_) => None,
        None => Some(first.as_str()),
    }
}

/// Estimates costs from a catalog. Cheap to clone; the server keeps one and
/// calls it during a turn (live usage) and when a turn ends.
#[derive(Debug, Clone)]
pub struct CostEstimator {
    catalog: Arc<Catalog>,
}

impl CostEstimator {
    /// An estimator over `catalog` (for example
    /// `Catalog::load_with_overlay(...)` from `ac-llm`).
    pub fn new(catalog: Arc<Catalog>) -> Self {
        Self { catalog }
    }

    /// The catalog in use.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The catalog key `model` resolves to; see [`resolve_model`].
    pub fn resolve(&self, model: &str) -> Option<&str> {
        resolve_model(&self.catalog, model)
    }

    /// The context window the catalog lists for `model`, when it resolves.
    pub fn context_window(&self, model: &str) -> Option<u64> {
        let key = self.resolve(model)?;
        self.catalog.get(key)?.context_window
    }

    /// An estimated cost for `tokens` on `model`, labelled `estimated`.
    /// `None` when the model does not resolve, input or output tokens are
    /// not reported, or a price a non-zero count needs is unknown.
    ///
    /// `tokens` are a turn's figures, summed over every model request in
    /// the turn, so they are priced with [`Catalog::estimate_cost_summed`]:
    /// the catalog's long-context tier applies to one request's input and
    /// is never chosen from a sum (which would overprice a turn of many
    /// short requests by up to about two times). When a request did cross
    /// the threshold, the estimate is a lower bound.
    ///
    /// The protocol does not say how many cache writes used the longer cache
    /// lifetime, so every cache write is priced at the default lifetime's
    /// price.
    pub fn estimate(&self, model: &str, tokens: &TokenUsage) -> Option<Cost> {
        let key = self.resolve(model)?;
        let usage = ac_llm::Usage {
            input_tokens: tokens.input,
            output_tokens: tokens.output,
            cache_read_tokens: tokens.cache_read,
            cache_write_tokens: tokens.cache_write,
            cache_write_long_tokens: None,
            reasoning_tokens: tokens.reasoning,
        };
        let est = self.catalog.estimate_cost_summed(key, &usage)?;
        est.usd.is_finite().then(|| Cost {
            amount: est.usd,
            currency: USD.to_owned(),
            source: CostSource::Estimated,
        })
    }

    /// `usage` with its costs completed: every reported cost is kept (an
    /// unknown source is relabelled `estimated`, an invalid amount is
    /// dropped), and every missing cost is estimated where possible.
    ///
    /// Per-model entries are completed first, each with its own model. The
    /// top-level cost, when not reported, is the sum of the per-model costs
    /// if every model has one, otherwise an estimate from the top-level
    /// tokens with `model` (only when there is no per-model breakdown,
    /// because the breakdown says the turn used several prices). A sum
    /// containing any estimate is labelled `estimated`.
    ///
    /// One exception: when the breakdown is exactly one entry that reports
    /// no tokens and no usable cost, that model ran the whole turn, so its
    /// cost (and with it the top-level cost) is estimated from the
    /// top-level tokens and that entry's model. The entry's tokens stay
    /// absent: they are the driver's to report.
    ///
    /// Use this for live usage during a turn; [`crate::finalize_turn`] uses
    /// it for the final figures.
    pub fn complete(&self, mut usage: Usage, model: Option<&str>) -> Usage {
        for m in &mut usage.models {
            m.cost = m.cost.take().and_then(sanitize_reported);
            if m.cost.is_none() {
                m.cost = m.tokens.as_ref().and_then(|t| self.estimate(&m.model, t));
            }
        }
        if let ([only], Some(t)) = (usage.models.as_mut_slice(), usage.tokens.as_ref())
            && only.tokens.is_none()
            && only.cost.is_none()
        {
            only.cost = self.estimate(&only.model, t);
        }
        usage.cost = usage.cost.take().and_then(sanitize_reported);
        if usage.cost.is_none() {
            usage.cost = if usage.models.is_empty() {
                match (model, usage.tokens.as_ref()) {
                    (Some(model), Some(t)) => self.estimate(model, t),
                    _ => None,
                }
            } else {
                sum_costs(usage.models.iter().map(|m| m.cost.as_ref()))
            };
        }
        usage
    }
}

/// Keeps a reported cost when its amount is a finite, non-negative number.
/// A source this version does not know is not presented as reported.
fn sanitize_reported(mut c: Cost) -> Option<Cost> {
    if !(c.amount.is_finite() && c.amount >= 0.0) {
        return None;
    }
    if !c.source.is_known() {
        c.source = CostSource::Estimated;
    }
    if c.currency.trim().is_empty() {
        c.currency = USD.to_owned();
    }
    Some(c)
}

/// The sum of costs, or `None` if any is missing or the currencies differ.
fn sum_costs<'a>(costs: impl Iterator<Item = Option<&'a Cost>>) -> Option<Cost> {
    let mut acc: Option<Cost> = None;
    for c in costs {
        let c = c?;
        match &mut acc {
            None => acc = Some(c.clone()),
            Some(a) => {
                if a.currency != c.currency {
                    return None;
                }
                a.amount += c.amount;
                if a.source != c.source {
                    a.source = CostSource::Estimated;
                }
            }
        }
    }
    acc
}
