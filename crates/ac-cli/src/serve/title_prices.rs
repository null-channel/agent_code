//! Prices the Codex driver compares when it picks the cheapest model for a
//! title request. The driver does not know the model catalog; this hands it
//! a lookup by Codex model id, resolved to a catalog entry and priced the
//! same way the server prices a Codex turn ([`CostEstimator::estimate`],
//! which resolves the id with `ac_usage::resolve_model`).

use std::sync::Arc;

use ac_driver_codex::TitlePrices;
use ac_llm::Catalog;
use ac_protocol::model::TokenUsage;
use ac_usage::CostEstimator;

/// Input tokens of a typical title request (instructions and a first
/// prompt).
const TYPICAL_INPUT: u64 = 1_000;
/// Output tokens of a typical title.
const TYPICAL_OUTPUT: u64 = 20;

/// What a typical title request costs on a model at the catalog's list
/// prices; `None` for a model the catalog does not price.
pub fn codex_title_prices(catalog: &Catalog) -> TitlePrices {
    let estimator = CostEstimator::new(Arc::new(catalog.clone()));
    let tokens = TokenUsage {
        input: Some(TYPICAL_INPUT),
        output: Some(TYPICAL_OUTPUT),
        ..TokenUsage::default()
    };
    TitlePrices::new(move |model| estimator.estimate(model, &tokens).map(|c| c.amount))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_codex_model_ids_from_the_catalog() {
        let catalog = Catalog::bundled().unwrap();
        let prices = codex_title_prices(&catalog);
        // A Codex model id is the catalog id without the vendor.
        let mini = prices.price("gpt-5.4-mini").unwrap();
        let sol = prices.price("gpt-6.2-sol").unwrap();
        assert!(mini < sol, "{mini} {sol}");
        // 1000 input at $0.75/M and 20 output at $4.50/M.
        assert!((mini - 0.00084).abs() < 1e-9, "{mini}");
        assert_eq!(prices.price("openai/gpt-5.4-mini"), Some(mini));
        assert_eq!(prices.price("gpt-unknown"), None);
    }
}
