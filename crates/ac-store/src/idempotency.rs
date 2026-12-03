//! Idempotency records (protocol.md section 6).
//!
//! A key is unique across the server. The same key with the same method and
//! params returns the first result; the same key with a different method or
//! different params is a conflict the caller reports as `invalid_params`.
//! Records are kept at least [`IDEMPOTENCY_RETENTION`].
//!
//! Params are compared by a SHA-256 digest of their canonical JSON (object
//! keys sorted at every depth, whatever serde_json's map order is in this
//! build), with the top-level `idempotency_key` member removed, so the digest
//! does not depend on key order or on the key itself.

use std::time::Duration;

use ac_protocol::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::auth::hex;
use crate::codec::{from_json, ms, to_json};
use crate::error::Result;
use crate::handle::Store;

/// The minimum time a record is kept: 24 hours.
pub const IDEMPOTENCY_RETENTION: Duration = Duration::from_secs(24 * 60 * 60);

/// The result of looking up or recording a key.
#[derive(Debug, Clone, PartialEq)]
pub enum Idempotency {
    /// No record for this key: act, then [`Store::idempotency_record`].
    Miss,
    /// The key was used with the same method and params: return this result
    /// without acting.
    Hit(Value),
    /// The key was used with a different method or different params:
    /// `invalid_params`.
    Conflict {
        /// The method the key was first used with.
        method: String,
        /// True when the method matches but the params differ.
        same_method: bool,
    },
}

/// The result of [`Store::idempotency_record`].
#[derive(Debug, Clone, PartialEq)]
pub enum Recorded {
    /// The result was stored under the key.
    Stored,
    /// An identical call recorded its result first; return this one instead.
    AlreadyRecorded(Value),
    /// The key was taken by a different method or different params.
    Conflict {
        /// The method the key was first used with.
        method: String,
        /// True when the method matches but the params differ.
        same_method: bool,
    },
}

/// The digest used to compare params: the same params give the same digest
/// whatever order their object keys arrive in, at every depth.
pub fn params_digest(params: &Value) -> String {
    // The key is skipped while building the canonical copy rather than
    // removed afterwards: with `preserve_order`, `Map::remove` swaps the last
    // entry into the removed slot, which would break the sorted order.
    let v = match params {
        Value::Object(m) => canonical_object(m, Some("idempotency_key")),
        other => canonical(other),
    };
    let bytes = serde_json::to_vec(&v).unwrap_or_default();
    hex(&Sha256::digest(&bytes))
}

/// A copy of `v` with the keys of every object inserted in sorted order.
///
/// serde_json's map keeps insertion order when its `preserve_order` feature
/// is on (which feature unification can switch on in any build) and sorts
/// keys otherwise. Rebuilding each object in sorted order gives the same
/// serialisation either way.
fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => canonical_object(m, None),
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// [`canonical`] for an object, leaving out the member `skip` if given.
fn canonical_object(m: &Map<String, Value>, skip: Option<&str>) -> Value {
    let mut entries: Vec<(&String, &Value)> =
        m.iter().filter(|(k, _)| Some(k.as_str()) != skip).collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    Value::Object(
        entries
            .into_iter()
            .map(|(k, v)| (k.clone(), canonical(v)))
            .collect(),
    )
}

fn lookup(c: &Connection, key: &str, method: &str, digest: &str) -> Result<Idempotency> {
    let row: Option<(String, String, String)> = c
        .prepare_cached("SELECT method, params_digest, result FROM idempotency WHERE key = ?1")?
        .query_row([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    Ok(match row {
        None => Idempotency::Miss,
        Some((m, d, result)) if m == method && d == digest => {
            Idempotency::Hit(from_json("idempotency", key, &result)?)
        }
        Some((m, _, _)) => Idempotency::Conflict {
            same_method: m == method,
            method: m,
        },
    })
}

impl Store {
    /// Looks up a key for a call to `method` with `params`.
    pub async fn idempotency_lookup(
        &self,
        key: String,
        method: String,
        params: Value,
    ) -> Result<Idempotency> {
        let digest = params_digest(&params);
        self.read(move |c| lookup(c, &key, &method, &digest)).await
    }

    /// Records the result of a call. If the key was recorded meanwhile (two
    /// identical calls raced), nothing is overwritten and the existing record
    /// is reported instead.
    pub async fn idempotency_record(
        &self,
        key: String,
        method: String,
        params: Value,
        result: Value,
        now: Timestamp,
    ) -> Result<Recorded> {
        let digest = params_digest(&params);
        self.write(move |c| {
            match lookup(c, &key, &method, &digest)? {
                Idempotency::Miss => {}
                Idempotency::Hit(v) => return Ok(Recorded::AlreadyRecorded(v)),
                Idempotency::Conflict {
                    method,
                    same_method,
                } => {
                    return Ok(Recorded::Conflict {
                        method,
                        same_method,
                    });
                }
            }
            c.execute(
                "INSERT INTO idempotency (key, method, params_digest, result, created_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![key, method, digest, to_json("result", &result)?, ms(now)],
            )?;
            Ok(Recorded::Stored)
        })
        .await
    }

    /// Deletes records older than `retention` before `now`. `retention` is
    /// raised to [`IDEMPOTENCY_RETENTION`] if shorter, so records always live
    /// at least 24 hours. Returns how many were deleted.
    pub async fn prune_idempotency(&self, now: Timestamp, retention: Duration) -> Result<u64> {
        let keep = retention.max(IDEMPOTENCY_RETENTION);
        let keep_ms = i64::try_from(keep.as_millis()).unwrap_or(i64::MAX);
        let cutoff = now.unix_millis().saturating_sub(keep_ms);
        self.write(move |c| {
            Ok(c.execute("DELETE FROM idempotency WHERE created_ms < ?1", [cutoff])? as u64)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn digest_ignores_key_order_at_every_depth() {
        let a = json!({
            "session_id": "ses_1",
            "input": [{"type": "text", "text": "hi"}, {"b": 1, "a": {"y": 2, "x": 1}}],
            "config": {"model": "m", "effort": "high"},
            "idempotency_key": "k1",
        });
        let b = json!({
            "config": {"effort": "high", "model": "m"},
            "input": [{"text": "hi", "type": "text"}, {"a": {"x": 1, "y": 2}, "b": 1}],
            "session_id": "ses_1",
        });
        assert_eq!(params_digest(&a), params_digest(&b));
        // The key in the middle, with members after it.
        let c = json!({
            "input": [{"text": "hi", "type": "text"}, {"b": 1, "a": {"x": 1, "y": 2}}],
            "idempotency_key": "k9",
            "session_id": "ses_1",
            "config": {"effort": "high", "model": "m"},
        });
        assert_eq!(params_digest(&a), params_digest(&c));
        // The canonical form is the sorted serialisation, the same in every
        // build whatever serde_json's map order is.
        assert_eq!(
            serde_json::to_string(&canonical(&a)).unwrap(),
            r#"{"config":{"effort":"high","model":"m"},"idempotency_key":"k1","input":[{"text":"hi","type":"text"},{"a":{"x":1,"y":2},"b":1}],"session_id":"ses_1"}"#
        );
    }

    #[test]
    fn digest_still_tells_different_params_apart() {
        let a = json!({"input": [1, 2], "session_id": "ses_1"});
        let b = json!({"input": [2, 1], "session_id": "ses_1"});
        let c = json!({"input": [1, 2], "session_id": "ses_1", "nested": {"k": 1}});
        assert_ne!(params_digest(&a), params_digest(&b));
        assert_ne!(params_digest(&a), params_digest(&c));
        // Only the top-level idempotency_key is dropped.
        let d = json!({"input": [1, 2], "session_id": "ses_1", "nested": {"idempotency_key": 1}});
        assert_ne!(params_digest(&a), params_digest(&d));
    }
}
