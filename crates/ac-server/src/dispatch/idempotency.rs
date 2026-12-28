//! `idempotency_key` on mutating methods, with the semantics documented on
//! [`ac_protocol::methods::Idempotent`]:
//!
//! - a key is unique across the server and remembered (by the store) for at
//!   least 24 hours;
//! - a repeat with the same method and params returns the first result, or
//!   the first error, without acting again, even from another connection;
//! - the same key with a different method or params is `invalid_params`
//!   naming `idempotency_key`.
//!
//! Concurrent calls with one key are serialised by a per-key lock, so two
//! identical calls racing on two connections act once.
//!
//! Keys are at most [`MAX_KEY_BYTES`] long, and calls made before
//! `initialize` are never recorded (see [`super`]).
//!
//! Exceptions: an `internal_error` is not remembered, so a retry may
//! succeed. Results that carry a secret (`auth/token/create`,
//! `auth/pair/start`, `auth/pair/redeem`) are remembered without it, because
//! a secret is shown once and stored only as a hash; a repeat of such a call
//! gets `invalid_state` explaining that.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use ac_protocol::methods::names;
use ac_protocol::{ClientCall, ErrorCode, ErrorObject};
use ac_store::{Idempotency, Recorded};
use serde_json::{Value, json};

use super::{Ctx, Reply, run};

/// The longest `idempotency_key` accepted. Clients use 128-bit random
/// keys (32 hex digits or a UUID).
pub(crate) const MAX_KEY_BYTES: usize = 128;

/// Per-key async locks.
#[derive(Default)]
pub(crate) struct KeyLocks {
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl KeyLocks {
    fn get(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    fn release(&self, key: &str) {
        let mut map = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        if map.get(key).is_some_and(|l| Arc::strong_count(l) == 1) {
            map.remove(key);
        }
    }
}

fn carries_secret(method: &str) -> bool {
    [
        names::AUTH_TOKEN_CREATE,
        names::AUTH_PAIR_START,
        names::AUTH_PAIR_REDEEM,
    ]
    .contains(&method)
}

fn conflict() -> ErrorObject {
    ErrorObject::invalid_param(
        "idempotency_key",
        "this idempotency key was used with a different method or different params",
    )
}

fn replay(stored: Value) -> Result<Reply, ErrorObject> {
    if let Some(v) = stored.get("result") {
        return Ok(Reply::Value(v.clone()));
    }
    if let Some(e) = stored.get("error")
        && let Ok(e) = serde_json::from_value::<ErrorObject>(e.clone())
    {
        return Err(e);
    }
    Err(ErrorObject::invalid_state(
        "this call already succeeded; its secret was shown once and is not kept",
    ))
}

/// Runs a mutating call under its idempotency key.
pub(crate) async fn run_keyed(
    ctx: &mut Ctx<'_>,
    key: String,
    params: Value,
    call: ClientCall,
) -> Result<Reply, ErrorObject> {
    let method = call.method().to_owned();
    let lock_key = key.clone();
    let lock = ctx.shared.key_locks.get(&key);
    let guard = crate::probes::profile_async_lock!(IDEMPOTENCY, lock);
    let looked = {
        let (k, m, p) = (key.clone(), method.clone(), params.clone());
        ctx.shared
            .db
            .rpc(move |s| async move { s.idempotency_lookup(k, m, p).await })
            .await
    };
    let outcome = match looked {
        Err(e) => Err(e),
        Ok(Idempotency::Hit(stored)) => replay(stored),
        Ok(Idempotency::Conflict { .. }) => Err(conflict()),
        Ok(Idempotency::Miss) => {
            let out = run(ctx, call, &params).await;
            let record = match &out {
                Ok(Reply::Sent) => None,
                Ok(Reply::Value(_) | Reply::Pushed(Ok(_))) if carries_secret(&method) => {
                    Some(json!({"redacted": true}))
                }
                Ok(Reply::Value(v) | Reply::Pushed(Ok(v))) => Some(json!({ "result": v })),
                Ok(Reply::Pushed(Err(e))) | Err(e) if e.code == ErrorCode::INTERNAL_ERROR => None,
                Ok(Reply::Pushed(Err(e))) | Err(e) => Some(json!({ "error": e })),
            };
            // A response the actor already sent cannot be replaced.
            let sent = matches!(out, Ok(Reply::Pushed(_)));
            match record {
                None => out,
                Some(stored) => {
                    let now = ctx.shared.now();
                    let recorded = ctx
                        .shared
                        .db
                        .rpc(move |s| async move {
                            s.idempotency_record(key, method, params, stored, now).await
                        })
                        .await;
                    match recorded {
                        Ok(Recorded::Stored) | Err(_) => out,
                        _ if sent => out,
                        Ok(Recorded::AlreadyRecorded(first)) => replay(first),
                        Ok(Recorded::Conflict { .. }) => Err(conflict()),
                    }
                }
            }
        }
    };
    drop(guard);
    drop(lock);
    ctx.shared.key_locks.release(&lock_key);
    outcome
}
