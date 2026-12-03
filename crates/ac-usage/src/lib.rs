//! `ac-usage`: per-turn usage rows, rollups, cost estimation from the
//! catalog, export and formatting.
//!
//! Owner: C9 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/metrics.md` section 1. Usage is local and never leaves
//! the server.
//!
//! # Shape
//!
//! - [`finalize_turn`] turns a driver's report plus the server's own
//!   measurements into the turn's final `Usage` and its `UsageRow`.
//!   [`live_usage`] does the same for running figures during a turn.
//! - [`CostEstimator`] estimates a cost from the `ac-llm` catalog when none
//!   is reported, and resolves an agent's model name to a catalog entry
//!   ([`resolve_model`]). Cost is reported, else estimated (and labelled so),
//!   else absent. Nothing is ever invented.
//! - [`UsageQueries`] answers `usage/summary` and `usage/turns` from the
//!   store, grouping days in a [`LocalZone`].
//! - [`export`] writes the rows as CSV or JSON and reads them back.
//! - [`format`] turns usage into the six numbers' text, and tables for the
//!   command line. Its rules are published in `format-vectors.json`.
//!
//! Totals follow `ac_store::UsageTotals` everywhere (rewound turns count;
//! context is the latest value; billing is common or `mixed`).

mod error;
mod estimate;
mod finalize;
mod query;

pub mod export;
pub mod format;

pub use error::{Error, Result};
pub use estimate::{CostEstimator, USD, resolve_model};
pub use export::ExportFormat;
pub use finalize::{Measured, RowContext, Timing, TurnUsageInput, finalize_turn, live_usage};
pub use query::{LocalZone, UsageQueries, group_rows};
