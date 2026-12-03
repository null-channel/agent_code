//! Typed errors.

/// Everything an `ac-usage` call can fail with.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The store failed (including an unknown `group_by` or a bad cursor,
    /// which it reports as invalid arguments).
    #[error(transparent)]
    Store(#[from] ac_store::Error),
    /// A CSV export could not be read back.
    #[error("CSV line {line}: {reason}")]
    Csv {
        /// The 1-based line the problem is on.
        line: usize,
        /// What was wrong.
        reason: String,
    },
    /// A JSON export could not be written or read back.
    #[error("JSON export: {0}")]
    Json(#[from] serde_json::Error),
    /// Writing an export failed.
    #[error("export write failed: {0}")]
    Io(#[from] std::io::Error),
}

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
