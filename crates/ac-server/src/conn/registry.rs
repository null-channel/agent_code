//! Every open connection, so revoking a token (or its expiry) can close the
//! connections that authenticated with it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ac_protocol::{Timestamp, TokenId};

use crate::conn::outbound::Outbound;
use crate::hub::ConnectionId;
use crate::probes::{MutexGuard, profile_lock};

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
        profile_lock!(CONNECTIONS, self.conns)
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

    /// The connections whose token expired by `now` or is not in `valid`
    /// (revoked).
    pub(crate) fn invalid(&self, now: Timestamp, valid: &[TokenId]) -> Vec<ConnectionId> {
        self.lock()
            .iter()
            .filter(|(_, e)| !e.outbound.is_closed())
            .filter(|(_, e)| {
                e.token
                    .as_ref()
                    .is_some_and(|t| e.expires_at.is_some_and(|x| x <= now) || !valid.contains(t))
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Closes those of `ids` whose token is still invalid against `valid`,
    /// a token list read after `ids` were found (so a token created and
    /// used meanwhile is not mistaken for a revoked one). Returns how many
    /// were closed.
    pub(crate) fn close_invalid(
        &self,
        ids: &[ConnectionId],
        now: Timestamp,
        valid: &[TokenId],
    ) -> usize {
        let map = self.lock();
        let mut n = 0;
        for id in ids {
            let Some(e) = map.get(id) else { continue };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::NoopObserver;

    #[test]
    fn a_token_created_after_the_first_list_is_not_taken_for_revoked() {
        let reg = ConnRegistry::default();
        let now = Timestamp::now();
        let (fresh, revoked) = (TokenId::generate(), TokenId::generate());
        let a = Outbound::new(8, Arc::new(NoopObserver));
        let b = Outbound::new(8, Arc::new(NoopObserver));
        reg.add(1, a.clone());
        reg.add(2, b.clone());
        reg.set_token(1, fresh.clone(), None);
        reg.set_token(2, revoked, None);
        // The first list was read before `fresh` existed.
        let suspects = reg.invalid(now, &[]);
        assert_eq!(suspects.len(), 2);
        // The second list has it.
        assert_eq!(reg.close_invalid(&suspects, now, &[fresh]), 1);
        assert!(!a.is_closed());
        assert!(b.is_closed());
    }
}
