//! Formatting usage for people (metrics.md section 1.1 and 1.2).
//!
//! The rules are published as test vectors in `format-vectors.json` at the
//! root of this crate ([`VECTORS`]); this formatter is tested against them,
//! and the TypeScript and Lua clients test theirs against the same file.

mod numbers;
mod table;
mod view;

pub use numbers::{DASH, compact, compact_opt, count, count_opt, duration, money, percent, plural};
pub use table::{group_heading, summary_table, turns_table};
pub use view::{
    CostView, UsageView, changes_text, context_text, cost_labels, cost_view, labels, notes,
    time_text, tokens_text, turns_text,
};

/// The formatting test vectors (`crates/ac-usage/format-vectors.json`).
pub const VECTORS: &str = include_str!("../../format-vectors.json");
