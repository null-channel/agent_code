//! Idempotency records (protocol.md section 6).
//!
//! A key is unique across the server. The same key with the same method and
//! params returns the first result; the same key with a different method or
//! different params is a conflict the caller reports as `invalid_params`.
//! Records are kept at least [`IDEMPOTENCY_RETENTION`].
//!
//! Params are compared by a SHA-256 digest of their canonical JSON (object
//! keys sorted), with the top-level `idempotency_key` member removed, so the
//! digest does not depend on key order or on the key itself.

use std::time::Duration;

use ac_protocol::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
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

/// The digest used to compare params.
pub fn params_digest(params: &Value) -> String {
    let mut v = params.clone();
    if let Value::Object(m) = &mut v {
        m.remove("idempotency_key");
    }
    // serde_json's map is ordered by key (no `preserve_order`), so this
    // serialisation is canonical.
    let bytes = serde_json::to_vec(&v).unwrap_or_default();
    hex(&Sha256::digest(&bytes))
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
