//! The model catalog: context sizes and list prices for cost estimates.
//!
//! A bundled file ships with the crate; a user file can overlay it; a
//! caller-supplied URL can replace it on request ([`download_catalog`]).
//! Nothing here fetches anything on its own, and the crate contains no
//! catalog URL. An unknown price yields no estimate ("not available"),
//! never a guess.

mod download;

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::events::Usage;

pub use download::download_catalog;

/// The bundled catalog file.
pub const BUNDLED_CATALOG: &str = include_str!("../../catalog/models.json");

/// The catalog file format version this crate reads.
pub const SCHEMA_VERSION: u32 = 1;

/// List prices in US dollars per million tokens. `None` means unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prices {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    /// Cache writes with the provider's default lifetime (Anthropic 5
    /// minutes, OpenAI 30 minutes).
    pub cache_write: Option<f64>,
    /// Cache writes with the provider's longer lifetime (Anthropic 1 hour,
    /// OpenAI 12 hours).
    #[serde(default)]
    pub cache_write_long: Option<f64>,
}

/// A second price tier for long prompts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LongContext {
    /// The tier applies when total input tokens exceed this.
    pub above_input_tokens: u64,
    pub price: Prices,
}

/// One model's entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogModel {
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub price: Option<Prices>,
    #[serde(default)]
    pub long_context: Option<LongContext>,
    /// The date (YYYY-MM-DD) the values were taken.
    pub as_of: String,
    /// Where the values came from.
    #[serde(default)]
    pub source: Option<String>,
}

/// The catalog. Keys are `vendor/model`, for example
/// `anthropic/claude-opus-5-5`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub schema: u32,
    pub as_of: String,
    pub models: BTreeMap<String, CatalogModel>,
}

/// A cost estimate from list prices. Always an estimate, never a charge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostEstimate {
    pub usd: f64,
    /// The `as_of` date of the prices used.
    pub as_of: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("catalog is not valid JSON for this schema: {0}")]
    Parse(String),
    #[error("catalog is invalid: {0}")]
    Invalid(String),
    #[error("catalog file error: {0}")]
    Io(String),
    #[error("catalog download failed: {0}")]
    Download(String),
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn check_prices(key: &str, p: &Prices) -> Result<(), CatalogError> {
    for (name, v) in [
        ("input", p.input),
        ("output", p.output),
        ("cache_read", p.cache_read),
        ("cache_write", p.cache_write),
        ("cache_write_long", p.cache_write_long),
    ] {
        if let Some(v) = v
            && !(v.is_finite() && v >= 0.0)
        {
            return Err(CatalogError::Invalid(format!(
                "{key}: price {name} must be a non-negative number"
            )));
        }
    }
    Ok(())
}

impl Catalog {
    /// The catalog bundled with this crate.
    pub fn bundled() -> Result<Self, CatalogError> {
        Self::from_json(BUNDLED_CATALOG)
    }

    /// Parse and validate a catalog document.
    pub fn from_json(text: &str) -> Result<Self, CatalogError> {
        let c: Catalog =
            serde_json::from_str(text).map_err(|e| CatalogError::Parse(e.to_string()))?;
        c.validate()?;
        Ok(c)
    }

    /// Read and validate a catalog file.
    pub fn load_file(path: &Path) -> Result<Self, CatalogError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| CatalogError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json(&text)
    }

    /// The bundled catalog with a user file laid over it, when one is given.
    pub fn load_with_overlay(overlay: Option<&Path>) -> Result<Self, CatalogError> {
        let mut c = Self::bundled()?;
        if let Some(p) = overlay {
            c.overlay(Self::load_file(p)?);
        }
        Ok(c)
    }

    pub fn validate(&self) -> Result<(), CatalogError> {
        if self.schema != SCHEMA_VERSION {
            return Err(CatalogError::Invalid(format!(
                "schema {} is not supported (expected {SCHEMA_VERSION})",
                self.schema
            )));
        }
        if !valid_date(&self.as_of) {
            return Err(CatalogError::Invalid("as_of must be YYYY-MM-DD".to_owned()));
        }
        for (key, m) in &self.models {
            match key.split_once('/') {
                Some((v, id)) if !v.is_empty() && !id.is_empty() => {}
                _ => {
                    return Err(CatalogError::Invalid(format!(
                        "key {key:?} must be vendor/model"
                    )));
                }
            }
            if !valid_date(&m.as_of) {
                return Err(CatalogError::Invalid(format!(
                    "{key}: as_of must be YYYY-MM-DD"
                )));
            }
            if m.context_window == Some(0) || m.max_output_tokens == Some(0) {
                return Err(CatalogError::Invalid(format!(
                    "{key}: limits must be positive"
                )));
            }
            if let Some(p) = &m.price {
                check_prices(key, p)?;
            }
            if let Some(l) = &m.long_context {
                if l.above_input_tokens == 0 {
                    return Err(CatalogError::Invalid(format!(
                        "{key}: long_context threshold must be positive"
                    )));
                }
                check_prices(key, &l.price)?;
            }
        }
        Ok(())
    }

    /// Lay `other` over this catalog: its entries replace same-named ones.
    pub fn overlay(&mut self, other: Catalog) {
        if other.as_of > self.as_of {
            self.as_of = other.as_of;
        }
        self.models.extend(other.models);
    }

    pub fn get(&self, key: &str) -> Option<&CatalogModel> {
        self.models.get(key)
    }

    /// Estimate the cost of one request's `usage` on model `key`
    /// (`vendor/model`) at list prices.
    ///
    /// Use this for the usage of a single model request. The long-context
    /// tier ([`LongContext`]) is chosen when this one request's input
    /// exceeds the tier's threshold, which is how providers bill it. Do not
    /// pass usage summed over several requests (a turn's totals): the sum
    /// can cross the threshold when no single request did, and the whole
    /// sum would be priced at the higher tier. Use
    /// [`Catalog::estimate_cost_summed`] for that.
    ///
    /// `None` when the model is unknown, input or output tokens were not
    /// reported, or a price needed for a non-zero count is unknown.
    pub fn estimate_cost(&self, key: &str, usage: &Usage) -> Option<CostEstimate> {
        let m = self.get(key)?;
        let total_in = usage.total_input_tokens()?;
        let price = match &m.long_context {
            Some(l) if total_in > l.above_input_tokens => &l.price,
            _ => m.price.as_ref()?,
        };
        priced(m, price, usage)
    }

    /// Estimate the cost of `usage` summed over any number of requests
    /// (for example a turn's totals) on model `key` at list prices.
    ///
    /// Use this when you hold only totals and not each request's usage.
    /// The per-request long-context tier is never applied, because a sum
    /// says nothing about whether any one request crossed its threshold;
    /// every token is priced at the base tier. The result is therefore a
    /// lower bound when some request did cross it. For a single request's
    /// usage, [`Catalog::estimate_cost`] is exact and should be preferred.
    ///
    /// `None` in the same cases as [`Catalog::estimate_cost`], and when the
    /// model has no base price.
    pub fn estimate_cost_summed(&self, key: &str, usage: &Usage) -> Option<CostEstimate> {
        let m = self.get(key)?;
        priced(m, m.price.as_ref()?, usage)
    }
}

/// Prices `usage` at `price`, with `m`'s date.
fn priced(m: &CatalogModel, price: &Prices, usage: &Usage) -> Option<CostEstimate> {
    let long_writes = usage
        .cache_write_long_tokens
        .unwrap_or(0)
        .min(usage.cache_write_tokens.unwrap_or(0));
    let short_writes = usage.cache_write_tokens.unwrap_or(0) - long_writes;
    let parts = [
        (usage.input_tokens?, price.input),
        (usage.output_tokens?, price.output),
        (usage.cache_read_tokens.unwrap_or(0), price.cache_read),
        (short_writes, price.cache_write),
        (long_writes, price.cache_write_long),
    ];
    let mut usd = 0.0;
    for (tokens, per_million) in parts {
        if tokens == 0 {
            continue;
        }
        usd += tokens as f64 * per_million? / 1_000_000.0;
    }
    Some(CostEstimate {
        usd,
        as_of: m.as_of.clone(),
    })
}
