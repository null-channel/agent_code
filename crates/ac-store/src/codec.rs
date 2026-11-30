//! Conversions between protocol values and column values.
//!
//! Every decode returns [`Error::Corrupt`] on bad data instead of panicking.

use ac_protocol::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};

/// Serialises a value to a JSON string for a column.
pub(crate) fn to_json<T: Serialize + ?Sized>(what: &'static str, v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| Error::Encode {
        what,
        reason: e.to_string(),
    })
}

/// Parses a JSON column.
pub(crate) fn from_json<T: DeserializeOwned>(table: &'static str, key: &str, s: &str) -> Result<T> {
    serde_json::from_str(s).map_err(|e| Error::corrupt(table, key, e))
}

/// Parses an optional JSON column.
pub(crate) fn from_json_opt<T: DeserializeOwned>(
    table: &'static str,
    key: &str,
    s: Option<String>,
) -> Result<Option<T>> {
    s.map(|s| from_json(table, key, &s)).transpose()
}

/// A timestamp as stored: milliseconds since the epoch.
pub(crate) fn ms(t: Timestamp) -> i64 {
    t.unix_millis()
}

/// Reads a stored millisecond value.
pub(crate) fn ts(table: &'static str, key: &str, ms: i64) -> Result<Timestamp> {
    Timestamp::from_unix_millis(ms)
        .ok_or_else(|| Error::corrupt(table, key, format!("timestamp {ms} out of range")))
}

/// Reads an optional stored millisecond value.
pub(crate) fn ts_opt(table: &'static str, key: &str, ms: Option<i64>) -> Result<Option<Timestamp>> {
    ms.map(|m| ts(table, key, m)).transpose()
}

/// A `u64` for an `INTEGER` column. Values above `i64::MAX` cannot be stored.
pub(crate) fn int(what: &'static str, v: u64) -> Result<i64> {
    i64::try_from(v).map_err(|_| Error::Encode {
        what,
        reason: format!("{v} does not fit in a signed 64-bit integer"),
    })
}

/// Reads a non-negative `INTEGER` column.
pub(crate) fn uint(table: &'static str, key: &str, v: i64) -> Result<u64> {
    u64::try_from(v).map_err(|_| Error::corrupt(table, key, format!("negative value {v}")))
}

/// Reads an optional non-negative `INTEGER` column.
pub(crate) fn uint_opt(table: &'static str, key: &str, v: Option<i64>) -> Result<Option<u64>> {
    v.map(|v| uint(table, key, v)).transpose()
}

/// Parses a typed id column.
pub(crate) fn id<T>(table: &'static str, key: &str, s: &str) -> Result<T>
where
    T: TryFrom<String, Error = ac_protocol::IdError>,
{
    T::try_from(s.to_owned()).map_err(|e| Error::corrupt(table, key, e))
}

/// Converts a caller-supplied page size to a SQL limit (at least 1).
pub(crate) fn limit(v: Option<u32>, default: u32, max: u32) -> i64 {
    i64::from(v.unwrap_or(default).clamp(1, max))
}

/// The opaque paging cursor format used everywhere: `<ms>:<tiebreak>`.
pub(crate) fn encode_cursor(ms: i64, tiebreak: &str) -> String {
    format!("{ms}:{tiebreak}")
}

/// Parses a cursor made by [`encode_cursor`].
pub(crate) fn decode_cursor(cursor: &str) -> Result<(i64, String)> {
    let (ms, rest) = cursor
        .split_once(':')
        .ok_or_else(|| Error::InvalidCursor(cursor.to_owned()))?;
    let ms: i64 = ms
        .parse()
        .map_err(|_| Error::InvalidCursor(cursor.to_owned()))?;
    if rest.is_empty() {
        return Err(Error::InvalidCursor(cursor.to_owned()));
    }
    Ok((ms, rest.to_owned()))
}

/// Length of a stored JSON string as a byte count.
pub(crate) fn byte_len(s: &str) -> i64 {
    i64::try_from(s.len()).unwrap_or(i64::MAX)
}
