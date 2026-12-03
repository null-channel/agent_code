//! Reading times and durations from the command line: `7d`, `24h`, `30m`,
//! `2w`, `90s`, a date (`2026-11-01`, midnight UTC) or an RFC 3339 time.

use std::time::Duration;

use ac_protocol::Timestamp;
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time};

use crate::error::{CliError, CliResult};

/// A duration such as `7d`, `24h`, `30m`, `2w` or `90s`.
pub fn duration(s: &str) -> CliResult<Duration> {
    let s = s.trim();
    let bad = || CliError::new(format!("`{s}` is not a duration like 7d, 24h, 30m or 2w"));
    let split = s.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?;
    let (n, unit) = s.split_at(split);
    let n: u64 = n.parse().map_err(|_| bad())?;
    let secs = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 7 * 86_400,
        _ => return Err(bad()),
    };
    Ok(Duration::from_secs(n.saturating_mul(secs)))
}

/// A point in time: an age before `now`, a date, or an RFC 3339 time.
pub fn instant(s: &str, now: OffsetDateTime) -> CliResult<Timestamp> {
    if let Ok(d) = duration(s) {
        let d = time::Duration::try_from(d).map_err(|e| CliError::new(e.to_string()))?;
        return Ok(Timestamp::from_datetime(now - d));
    }
    if let Ok(t) = Timestamp::parse(s) {
        return Ok(t);
    }
    if let Some(d) = date(s) {
        return Ok(Timestamp::from_datetime(
            PrimitiveDateTime::new(d, Time::MIDNIGHT).assume_utc(),
        ));
    }
    Err(CliError::new(format!(
        "`{s}` is not an age like 7d, a date like 2026-11-01, or an RFC 3339 time"
    )))
}

fn date(s: &str) -> Option<Date> {
    let mut parts = s.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u8 = parts.next()?.parse().ok()?;
    let d: u8 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::from_calendar_date(y, time::Month::try_from(m).ok()?, d).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration("7d").unwrap(), Duration::from_secs(7 * 86_400));
        assert_eq!(duration("30m").unwrap(), Duration::from_secs(1800));
        assert!(duration("7").is_err());
        assert!(duration("d").is_err());
        assert!(duration("3y").is_err());
    }

    #[test]
    fn instants() {
        let now = OffsetDateTime::from_unix_timestamp(1_000_000).unwrap();
        assert_eq!(
            instant("1h", now).unwrap().unix_millis(),
            (1_000_000 - 3600) * 1000
        );
        assert_eq!(
            instant("1970-01-02", now).unwrap().unix_millis(),
            86_400 * 1000
        );
        assert!(instant("yesterday", now).is_err());
    }
}
