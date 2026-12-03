//! Every open connection, so revoking a token (or its expiry) can close the
//! connections that authenticated with it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::{TokenId, Timestamp};

use crate::conn::outbound::Outbound;
use crate::hub::ConnectionId;

struct Entry {
    token: Option<TokenId>,
    expires_at: Option<Timestamp>,
    outbound: Arc<Outbound>,
}

#[derive(Default)]
pub(crate) struct ConnRegistry {
    conns: Mutex<HashMap<ConnectionId, Entry>>,
}

impl ConnRegistry {
    fn lock(&self) -> MutexGuard<'_, HashMap<ConnectionId, Entry>> {
        self.conns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add(&self, id: ConnectionId, outbound: Arc<Outbound>) {
        self.lock().insert(
            id,
            Entry {
                token: None,
                expires_at: None,
                outbound,
            },
        );
    }

    pub(crate) fn set_token(
        &self,
        id: ConnectionId,
        token: TokenId,
        expires_at: Option<Timestamp>,
    ) {
        if let Some(e) = self.lock().get_mut(&id) {
            e.token = Some(token);
            e.expires_at = expires_at;
        }
    }

    /// Closes every connection whose token expired before `now` or is not
    /// in `valid` (revoked). Returns how many were closed.
    pub(crate) fn close_invalid(&self, now: Timestamp, valid: &[TokenId]) -> usize {
        let mut n = 0;
        for e in self.lock().values() {
            let Some(token) = &e.token else { continue };
            let expired = e.expires_at.is_some_and(|x| x <= now);
            if (expired || !valid.contains(token)) && !e.outbound.is_closed() {
                e.outbound.close();
                n += 1;
            }
        }
        n
    }

    pub(crate) fn remove(&self, id: ConnectionId) {
        self.lock().remove(&id);
    }

    /// Closes every connection that authenticated with `token`, except
    /// `keep` (the caller, which closes itself after its response).
    pub(crate) fn close_token(&self, token: &TokenId, keep: ConnectionId) {
        for (id, e) in self.lock().iter() {
            if *id != keep && e.token.as_ref() == Some(token) {
                e.outbound.close();
            }
        }
    }
}
