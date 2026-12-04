//! Which model makes the title, at which reasoning effort.
//!
//! 1. `title_model` from the agent's settings, when set.
//! 2. Otherwise the cheapest model `model/list` offers (hidden ones left
//!    out) by [`TitlePrices`]; the first listed among equals.
//! 3. When no listed model has a price, the session's own model (Codex's
//!    default when the session names none).
//!
//! Always at the lowest reasoning effort the model supports
//! ([`lowest_effort`]); no effort is sent when the model lists none or is
//! not in the list.

use super::TitlePrices;
use crate::config::find_model;
use crate::wire::client::Model;

/// Reasoning efforts Codex knows, lowest first. An effort not named here
/// ranks above all of them.
const EFFORTS: [&str; 6] = ["none", "minimal", "low", "medium", "high", "xhigh"];

/// The model and effort of a title request; `None` leaves the choice to
/// Codex.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleChoice {
    /// The model (`model` on `thread/start` and `turn/start`).
    pub model: Option<String>,
    /// The effort (`effort` on `turn/start`).
    pub effort: Option<String>,
}

/// The lowest effort `model` supports; among efforts Codex does not name,
/// the first listed.
pub fn lowest_effort(model: &Model) -> Option<String> {
    model
        .supported_reasoning_efforts
        .iter()
        .map(|e| e.reasoning_effort.as_str())
        .filter(|e| !e.is_empty())
        .enumerate()
        .min_by_key(|(i, e)| {
            let rank = EFFORTS.iter().position(|k| k == e).unwrap_or(EFFORTS.len());
            (rank, *i)
        })
        .map(|(_, e)| e.to_owned())
}

fn effort_of(models: &[Model], id: &str) -> Option<String> {
    find_model(models, id).and_then(lowest_effort)
}

/// Chooses the model and effort; see the module documentation.
pub fn choose(
    models: &[Model],
    title_model: Option<&str>,
    session_model: Option<&str>,
    prices: Option<&TitlePrices>,
) -> TitleChoice {
    if let Some(id) = title_model {
        return TitleChoice {
            model: Some(id.to_owned()),
            effort: effort_of(models, id),
        };
    }
    if let Some(prices) = prices {
        let cheapest = models
            .iter()
            .filter(|m| !m.hidden)
            .filter_map(|m| prices.price(m.slug()).map(|p| (p, m)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, m)) = cheapest {
            return TitleChoice {
                model: Some(m.slug().to_owned()),
                effort: lowest_effort(m),
            };
        }
    }
    match session_model {
        Some(id) => TitleChoice {
            model: Some(id.to_owned()),
            effort: effort_of(models, id),
        },
        None => match models.iter().find(|m| m.is_default && !m.hidden) {
            Some(m) => TitleChoice {
                model: Some(m.slug().to_owned()),
                effort: lowest_effort(m),
            },
            None => TitleChoice::default(),
        },
    }
}
