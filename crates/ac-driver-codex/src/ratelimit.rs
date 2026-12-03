//! `account/rateLimits/updated` snapshots to rate-limit events.
//!
//! A `RateLimitSnapshot` has a `primary` and a `secondary` window (for
//! ChatGPT plans, five hours and a week). Each window present becomes one
//! [`RateLimitInfo`], named by its duration. A window at 100% (or a
//! snapshot with `rateLimitReachedType`) is `rejected`, 80% or more is
//! `warning`, anything else `allowed`.

use ac_protocol::Timestamp;
use ac_protocol::driver::{RateLimitInfo, RateLimitStatus};
use serde_json::Value;

/// Share of a window from which the status is `warning`.
const WARNING_AT: f64 = 0.8;

fn window_name(minutes: Option<u64>, fallback: &str) -> String {
    match minutes {
        Some(m) if m > 0 && m % (60 * 24 * 7) == 0 => format!("{}w", m / (60 * 24 * 7)),
        Some(m) if m > 0 && m % (60 * 24) == 0 => format!("{}d", m / (60 * 24)),
        Some(m) if m > 0 && m % 60 == 0 => format!("{}h", m / 60),
        Some(m) if m > 0 => format!("{m}m"),
        _ => fallback.to_owned(),
    }
}

/// The rate-limit infos in a snapshot.
pub fn infos(snapshot: &Value) -> Vec<RateLimitInfo> {
    let reached = snapshot
        .get("rateLimitReachedType")
        .is_some_and(|v| !v.is_null());
    let prefix = snapshot
        .get("limitName")
        .or_else(|| snapshot.get("limitId"))
        .and_then(Value::as_str);
    let mut out = Vec::new();
    for key in ["primary", "secondary"] {
        let Some(w) = snapshot.get(key).filter(|w| w.is_object()) else {
            continue;
        };
        let used = w
            .get("usedPercent")
            .and_then(Value::as_f64)
            .map(|p| p / 100.0);
        let minutes = w.get("windowDurationMins").and_then(Value::as_u64);
        let name = window_name(minutes, key);
        let status = match used {
            Some(u) if u >= 1.0 => RateLimitStatus::Rejected,
            _ if reached => RateLimitStatus::Rejected,
            Some(u) if u >= WARNING_AT => RateLimitStatus::Warning,
            _ => RateLimitStatus::Allowed,
        };
        let resets_at = w
            .get("resetsAt")
            .and_then(Value::as_i64)
            .and_then(|s| Timestamp::from_unix_millis(s.saturating_mul(1000)));
        out.push(RateLimitInfo {
            status,
            limit: Some(match prefix {
                Some(p) => format!("{p} {name}"),
                None => name,
            }),
            used_fraction: used.map(|u| u.clamp(0.0, 1.0)),
            resets_at,
            message: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_both_windows() {
        let v = json!({
            "primary": {"usedPercent": 85, "windowDurationMins": 300, "resetsAt": 1_800_000_000},
            "secondary": {"usedPercent": 10, "windowDurationMins": 10080},
            "credits": null
        });
        let i = infos(&v);
        assert_eq!(i.len(), 2);
        assert_eq!(i[0].status, RateLimitStatus::Warning);
        assert_eq!(i[0].limit.as_deref(), Some("5h"));
        assert!(i[0].resets_at.is_some());
        assert_eq!(i[1].limit.as_deref(), Some("1w"));
        assert_eq!(i[1].status, RateLimitStatus::Allowed);
    }
}
