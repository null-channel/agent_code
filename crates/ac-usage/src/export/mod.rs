//! Export of the per-turn rows (`agentcode usage export`).
//!
//! Two formats carry the same rows in the same order (oldest first):
//!
//! - CSV, one column per stored number; see [`csv`].
//! - JSON, an array of `UsageRow` objects exactly as `usage/turns` returns
//!   them (absent members left out).

pub mod csv;

use std::io::Write;

use ac_protocol::Timestamp;
use ac_protocol::methods::usage::{UsageFilter, UsageRow};

use crate::error::Result;
use crate::query::UsageQueries;

pub use self::csv::{COLUMNS, from_csv, to_csv, write_csv};

/// An export format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// RFC 4180 CSV with a header line.
    Csv,
    /// A JSON array of usage rows.
    Json,
}

impl ExportFormat {
    /// Parses `csv` or `json` (as on the command line).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "csv" => Some(Self::Csv),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    /// The usual file extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }
}

/// Writes `rows` as a pretty-printed JSON array followed by a newline.
pub fn write_json(w: &mut impl Write, rows: &[UsageRow]) -> Result<()> {
    serde_json::to_writer_pretty(&mut *w, rows)?;
    w.write_all(b"\n")?;
    Ok(())
}

/// `rows` as a JSON string.
pub fn to_json(rows: &[UsageRow]) -> Result<String> {
    let mut s = serde_json::to_string_pretty(rows)?;
    s.push('\n');
    Ok(s)
}

/// Reads rows back from [`to_json`] output.
pub fn from_json(text: &str) -> Result<Vec<UsageRow>> {
    Ok(serde_json::from_str(text)?)
}

/// Writes `rows` in `format`.
pub fn write_rows(w: &mut impl Write, rows: &[UsageRow], format: ExportFormat) -> Result<()> {
    match format {
        ExportFormat::Csv => write_csv(w, rows),
        ExportFormat::Json => write_json(w, rows),
    }
}

impl UsageQueries {
    /// Writes every row in the range and filter, oldest first, in `format`.
    pub async fn export(
        &self,
        w: &mut (impl Write + Send),
        since: Option<Timestamp>,
        until: Option<Timestamp>,
        filter: Option<UsageFilter>,
        format: ExportFormat,
    ) -> Result<usize> {
        let rows = self.rows(since, until, filter).await?;
        write_rows(w, &rows, format)?;
        Ok(rows.len())
    }
}
