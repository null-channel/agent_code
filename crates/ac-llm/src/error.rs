//! Typed provider errors, retry classification and a backoff helper.

use std::time::Duration;

/// An error from a model provider. Messages never contain API keys.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LlmError {
    /// The key is missing, invalid or revoked (HTTP 401).
    #[error("authentication failed: {0}")]
    Authentication(String),
    /// The credential may not do this, or billing blocks it (HTTP 402/403).
    #[error("permission denied: {0}")]
    Permission(String),
    /// Too many requests (HTTP 429). `quota_exhausted` marks a spend or
    /// credit limit, which retrying does not fix.
    #[error("rate limited: {message}")]
    RateLimited {
        message: String,
        retry_after: Option<Duration>,
        quota_exhausted: bool,
    },
    /// The provider is temporarily overloaded (HTTP 529/503).
    #[error("provider overloaded: {message}")]
    Overloaded {
        message: String,
        retry_after: Option<Duration>,
    },
    /// The provider failed internally (HTTP 5xx other than overload), or
    /// reported a conflict worth retrying (HTTP 409).
    #[error("provider error (status {status}): {message}")]
    Server { status: u16, message: String },
    /// The request was rejected as invalid (HTTP 400/404/413/422).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// The prompt does not fit the model's context window.
    #[error("context too long: {0}")]
    ContextTooLong(String),
    /// The connection failed or dropped.
    #[error("network error: {0}")]
    Network(String),
    /// The provider answered in a shape we do not understand.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The provider or model id is not configured.
    #[error("configuration error: {0}")]
    Config(String),
}

impl LlmError {
    /// Whether retrying the same request may succeed. The caller decides
    /// whether to retry.
    pub fn is_retryable(&self) -> bool {
        match self {
            LlmError::RateLimited {
                quota_exhausted, ..
            } => !quota_exhausted,
            LlmError::Overloaded { .. } | LlmError::Server { .. } | LlmError::Network(_) => true,
            LlmError::Authentication(_)
            | LlmError::Permission(_)
            | LlmError::InvalidRequest(_)
            | LlmError::ContextTooLong(_)
            | LlmError::Protocol(_)
            | LlmError::Config(_) => false,
        }
    }

    /// The delay the provider asked for, if any.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            LlmError::RateLimited { retry_after, .. }
            | LlmError::Overloaded { retry_after, .. } => *retry_after,
            _ => None,
        }
    }

    pub(crate) fn network(err: reqwest::Error) -> Self {
        // `without_url` keeps URLs out of messages; keys travel in headers
        // and never appear in reqwest errors.
        let err = err.without_url();
        let mut msg = err.to_string();
        let mut source = std::error::Error::source(&err);
        while let Some(s) = source {
            msg.push_str(": ");
            msg.push_str(&s.to_string());
            source = s.source();
        }
        LlmError::Network(msg)
    }
}

/// Exponential backoff: `base * 2^attempt`, capped at `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    pub base: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            base: Duration::from_millis(500),
            max: Duration::from_secs(30),
        }
    }
}

impl Backoff {
    /// The delay before retry number `attempt` (0 for the first retry).
    pub fn delay(&self, attempt: u32) -> Duration {
        let factor = 2u32.saturating_pow(attempt.min(30));
        self.base.saturating_mul(factor).min(self.max)
    }

    /// The delay before retry `attempt` after `err`: the provider's
    /// `retry-after` when it gave one, otherwise [`Backoff::delay`] scaled
    /// by `jitter` (a caller-supplied random number in `0.0..=1.0`, "full
    /// jitter"). Returns `None` when the error is not retryable.
    pub fn delay_for(&self, err: &LlmError, attempt: u32, jitter: f64) -> Option<Duration> {
        if !err.is_retryable() {
            return None;
        }
        if let Some(d) = err.retry_after() {
            return Some(d);
        }
        let j = if jitter.is_finite() {
            jitter.clamp(0.0, 1.0)
        } else {
            1.0
        };
        Some(self.delay(attempt).mul_f64(j))
    }
}

/// Parse a `retry-after` header given in seconds.
pub(crate) fn parse_retry_after(value: &str) -> Option<Duration> {
    let secs: f64 = value.trim().parse().ok()?;
    if secs.is_finite() && secs >= 0.0 {
        Some(Duration::from_secs_f64(secs.min(86_400.0)))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let b = Backoff::default();
        assert_eq!(b.delay(0), Duration::from_millis(500));
        assert_eq!(b.delay(1), Duration::from_secs(1));
        assert_eq!(b.delay(3), Duration::from_secs(4));
        assert_eq!(b.delay(20), Duration::from_secs(30));
        assert_eq!(b.delay(u32::MAX), Duration::from_secs(30));
    }

    #[test]
    fn delay_for_prefers_retry_after_and_skips_fatal() {
        let b = Backoff::default();
        let rl = LlmError::RateLimited {
            message: "x".into(),
            retry_after: Some(Duration::from_secs(7)),
            quota_exhausted: false,
        };
        assert_eq!(b.delay_for(&rl, 0, 0.5), Some(Duration::from_secs(7)));
        let net = LlmError::Network("x".into());
        assert_eq!(b.delay_for(&net, 2, 0.5), Some(Duration::from_secs(1)));
        assert_eq!(
            b.delay_for(&LlmError::Authentication("x".into()), 0, 0.5),
            None
        );
        let quota = LlmError::RateLimited {
            message: "x".into(),
            retry_after: None,
            quota_exhausted: true,
        };
        assert_eq!(b.delay_for(&quota, 0, 0.5), None);
    }

    #[test]
    fn retry_after_parses_seconds() {
        assert_eq!(parse_retry_after("12"), Some(Duration::from_secs(12)));
        assert_eq!(
            parse_retry_after(" 1.5 "),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), None);
        assert_eq!(parse_retry_after("-1"), None);
    }
}
