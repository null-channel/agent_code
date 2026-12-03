//! The usage seam: a turn's final usage and live usage during a turn
//! (metrics.md section 1), on `ac-usage`.
//!
//! [`CatalogUsage`] is the implementation: costs the agent reports are kept
//! (labelled `reported`), missing ones are estimated from a model catalog
//! (labelled `estimated`), and nothing is invented. Its default,
//! [`CatalogUsage::without_prices`], has an empty catalog and so estimates
//! nothing.

use std::sync::Arc;

use ac_llm::Catalog;
use ac_protocol::methods::UsageRow;
use ac_protocol::model::{Billing, Usage};
use ac_usage::{CostEstimator, TurnUsageInput};

pub use ac_usage::{LocalZone, Measured, RowContext, Timing};

/// What the server asks of usage accounting. Called inline by session
/// actors: keep it cheap.
pub trait UsageService: Send + Sync {
    /// A turn's final usage row; its `usage` is also the turn's `usage`.
    fn finalize_turn(&self, input: TurnUsageInput) -> UsageRow;

    /// Running figures during a turn, with cost completed and labelled.
    fn live_usage(&self, reported: Usage, model: Option<&str>, billing: Option<Billing>) -> Usage;
}

/// Usage on `ac-usage` with a model catalog for estimates.
#[derive(Debug, Clone)]
pub struct CatalogUsage {
    estimator: CostEstimator,
}

impl CatalogUsage {
    /// Estimates from `catalog` (for example `Catalog::load_with_overlay`).
    pub fn new(catalog: Arc<Catalog>) -> Self {
        Self {
            estimator: CostEstimator::new(catalog),
        }
    }

    /// Estimates from the catalog bundled with `ac-llm`.
    pub fn bundled() -> Result<Self, ac_llm::CatalogError> {
        Ok(Self::new(Arc::new(Catalog::bundled()?)))
    }

    /// No prices: reported costs are kept, nothing is estimated.
    pub fn without_prices() -> Self {
        Self::new(Arc::new(Catalog {
            schema: 1,
            as_of: String::new(),
            models: Default::default(),
        }))
    }

    /// The estimator, for callers that want to price something themselves.
    pub fn estimator(&self) -> &CostEstimator {
        &self.estimator
    }
}

impl Default for CatalogUsage {
    fn default() -> Self {
        Self::without_prices()
    }
}

impl UsageService for CatalogUsage {
    fn finalize_turn(&self, input: TurnUsageInput) -> UsageRow {
        ac_usage::finalize_turn(&self.estimator, input)
    }

    fn live_usage(&self, reported: Usage, model: Option<&str>, billing: Option<Billing>) -> Usage {
        ac_usage::live_usage(&self.estimator, reported, model, billing)
    }
}
