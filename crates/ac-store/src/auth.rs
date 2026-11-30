//! Access tokens and one-time pairing codes.
//!
//! Secrets are never stored. A token secret (`act_...`) or pairing code is
//! turned into a [`SecretHash`] (SHA-256) before it reaches the store, and
//! lookups are by hash.

use std::fmt;

use ac_protocol::model::{Scope, TokenInfo};
use ac_protocol::{Timestamp, TokenId};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

use crate::codec::{from_json, id, ms, to_json, ts, ts_opt};
#[cfg(doc)]
use crate::error::Error;
use crate::error::Result;
use crate::handle::Store;
use crate::rows::unique_to_conflict;

/// The SHA-256 hash of a token secret or pairing code, hex-encoded. The only
/// form in which secrets reach the database.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SecretHash(String);

impl SecretHash {
    /// Hashes a secret.
    pub fn of(secret: &str) -> Self {
        Self(hex(&Sha256::digest(secret.as_bytes())))
    }

    /// The hex digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not secret, but no reason to fill logs with it.
        write!(f, "SecretHash({}…)", self.0.get(..8).unwrap_or(""))
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Why [`Store::authenticate`] refused a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenCheck {
    /// The token is valid; `last_used_at` was updated.
    Valid(TokenInfo),
    /// No token has this secret (never issued, or revoked).
    Unknown,
    /// The token exists but expired.
    Expired(TokenInfo),
}

/// What a pairing code grants once redeemed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingGrant {
    /// Scopes for the redeemed token.
    pub scopes: Vec<Scope>,
    /// Name for the redeemed token, or `None` to use the client's.
    pub name: Option<String>,
    /// When the code stops working.
    pub expires_at: Timestamp,
}

/// The token to mint when a pairing code is redeemed. The caller generates
/// the id and secret; the store stores only the hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewToken {
    /// The new token's id.
    pub id: TokenId,
    /// Hash of the new token's secret.
    pub secret_hash: SecretHash,
    /// Name to use when the pairing did not set one.
    pub fallback_name: String,
}

/// Outcome of [`Store::redeem_pairing_code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redeem {
    /// The code was valid; it is now used up and this token exists.
    Redeemed(TokenInfo),
    /// No such code (never issued, or already used).
    Unknown,
    /// The code expired; it has been deleted.
    Expired,
}

const TOKEN_COLS: &str = "id, name, scopes, created_ms, last_used_ms, expires_ms";

fn token_from_row(r: &Row<'_>) -> Result<TokenInfo> {
    let key: String = r.get("id")?;
    let k = key.as_str();
    Ok(TokenInfo {
        id: id("token", k, k)?,
        name: r.get("name")?,
        scopes: from_json("token", k, &r.get::<_, String>("scopes")?)?,
        created_at: ts("token", k, r.get("created_ms")?)?,
        last_used_at: ts_opt("token", k, r.get("last_used_ms")?)?,
        expires_at: ts_opt("token", k, r.get("expires_ms")?)?,
    })
}

fn insert_token(c: &Connection, t: &TokenInfo, hash: &SecretHash) -> Result<()> {
    c.prepare_cached(
        "INSERT INTO token (id, name, scopes, secret_hash, created_ms, last_used_ms, expires_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        t.id.as_str(),
        t.name,
        to_json("scopes", &t.scopes)?,
        hash.as_str(),
        ms(t.created_at),
        t.last_used_at.map(ms),
        t.expires_at.map(ms),
    ])
    .map_err(|e| unique_to_conflict(e, || format!("token `{}` or its secret exists", t.id)))?;
    Ok(())
}

fn token_by_hash(c: &Connection, hash: &SecretHash) -> Result<Option<TokenInfo>> {
    let sql = format!("SELECT {TOKEN_COLS} FROM token WHERE secret_hash = ?1");
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query([hash.as_str()])?;
    rows.next()?.map(token_from_row).transpose()
}

impl Store {
    /// Stores a new token. [`Error::Conflict`] when the id or hash exists.
    pub async fn insert_token(&self, token: TokenInfo, secret_hash: SecretHash) -> Result<()> {
        self.write(move |c| insert_token(c, &token, &secret_hash))
            .await
    }

    /// The token with this secret hash, expired or not, without touching
    /// `last_used_at`.
    pub async fn token_by_hash(&self, secret_hash: SecretHash) -> Result<Option<TokenInfo>> {
        self.read(move |c| token_by_hash(c, &secret_hash)).await
    }

    /// Checks a secret at `now` and, when valid, records the use in
    /// `last_used_at`. One transaction.
    pub async fn authenticate(
        &self,
        secret_hash: SecretHash,
        now: Timestamp,
    ) -> Result<TokenCheck> {
        self.write(move |c| {
            let Some(mut t) = token_by_hash(c, &secret_hash)? else {
                return Ok(TokenCheck::Unknown);
            };
            if t.expires_at.is_some_and(|e| e <= now) {
                return Ok(TokenCheck::Expired(t));
            }
            c.prepare_cached("UPDATE token SET last_used_ms = ?2 WHERE id = ?1")?
                .execute(params![t.id.as_str(), ms(now)])?;
            t.last_used_at = Some(now);
            Ok(TokenCheck::Valid(t))
        })
        .await
    }

    /// Every token that has not been revoked, oldest first.
    pub async fn tokens(&self) -> Result<Vec<TokenInfo>> {
        self.read(|c| {
            let sql = format!("SELECT {TOKEN_COLS} FROM token ORDER BY created_ms, id");
            let mut st = c.prepare_cached(&sql)?;
            let mut rows = st.query([])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(token_from_row(r)?);
            }
            Ok(out)
        })
        .await
    }

    /// Revokes (deletes) a token. Returns `false` when it did not exist.
    pub async fn revoke_token(&self, token_id: TokenId) -> Result<bool> {
        self.write(move |c| {
            Ok(c.execute("DELETE FROM token WHERE id = ?1", [token_id.as_str()])? > 0)
        })
        .await
    }

    /// Deletes tokens that expired before `now`; returns how many.
    pub async fn prune_expired_tokens(&self, now: Timestamp) -> Result<u64> {
        self.write(move |c| {
            Ok(c.execute(
                "DELETE FROM token WHERE expires_ms IS NOT NULL AND expires_ms <= ?1",
                [ms(now)],
            )? as u64)
        })
        .await
    }

    /// Stores a one-time pairing code (by hash) with what it grants.
    pub async fn insert_pairing_code(
        &self,
        code_hash: SecretHash,
        grant: PairingGrant,
        now: Timestamp,
    ) -> Result<()> {
        self.write(move |c| {
            c.execute(
                "INSERT INTO pairing_code (code_hash, scopes, name, created_ms, expires_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    code_hash.as_str(),
                    to_json("scopes", &grant.scopes)?,
                    grant.name,
                    ms(now),
                    ms(grant.expires_at)
                ],
            )
            .map_err(|e| unique_to_conflict(e, || "pairing code already issued".to_owned()))?;
            Ok(())
        })
        .await
    }

    /// Redeems a pairing code atomically: the code is deleted and, if it was
    /// still valid at `now`, the token is created, in one transaction. Two
    /// concurrent redemptions of one code yield exactly one `Redeemed`.
    pub async fn redeem_pairing_code(
        &self,
        code_hash: SecretHash,
        now: Timestamp,
        token: NewToken,
    ) -> Result<Redeem> {
        self.write(move |c| {
            let row: Option<(String, Option<String>, i64)> = c
                .prepare_cached(
                    "DELETE FROM pairing_code WHERE code_hash = ?1 RETURNING scopes, name, expires_ms",
                )?
                .query_row([code_hash.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let Some((scopes, name, expires_ms)) = row else {
                return Ok(Redeem::Unknown);
            };
            if expires_ms <= ms(now) {
                return Ok(Redeem::Expired);
            }
            let info = TokenInfo {
                id: token.id,
                name: name.unwrap_or(token.fallback_name),
                scopes: from_json("pairing_code", "redeemed", &scopes)?,
                created_at: now,
                last_used_at: None,
                expires_at: None,
            };
            insert_token(c, &info, &token.secret_hash)?;
            Ok(Redeem::Redeemed(info))
        })
        .await
    }

    /// Deletes pairing codes that expired before `now`; returns how many.
    pub async fn prune_pairing_codes(&self, now: Timestamp) -> Result<u64> {
        self.write(move |c| {
            Ok(c.execute("DELETE FROM pairing_code WHERE expires_ms <= ?1", [ms(now)])? as u64)
        })
        .await
    }
}
