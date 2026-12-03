//! Typed errors of the telemetry component.

/// What can go wrong in `ac-telemetry`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The store failed.
    #[error("telemetry store error: {0}")]
    Store(#[from] ac_store::Error),
    /// The configured endpoint is not a URL this sender accepts.
    #[error("invalid telemetry endpoint `{endpoint}`: {reason}")]
    InvalidEndpoint {
        /// The rejected value.
        endpoint: String,
        /// Why it was rejected.
        reason: String,
    },
    /// The report could not be encoded (an invariant failure).
    #[error("could not encode the telemetry report: {0}")]
    Encode(#[from] serde_json::Error),
    /// The HTTP client could not be built.
    #[error("could not build the telemetry HTTP client: {0}")]
    Client(String),
}

/// Why a send failed. Kept short and free of response content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// The request did not complete within the timeout.
    #[error("timed out")]
    Timeout,
    /// The endpoint answered with a non-success status.
    #[error("endpoint answered HTTP {0}")]
    Status(u16),
    /// The connection or request failed.
    #[error("request failed: {0}")]
    Request(String),
}

/// Result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;
