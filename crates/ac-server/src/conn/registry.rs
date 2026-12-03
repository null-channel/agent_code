//! Every open connection, so revoking a token can close the connections
//! that authenticated with it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::TokenId;

use crate::conn::outbound::Outbound;
use crate::hub::ConnectionId;

struct Entry {
    token: Option<TokenId>,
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
                outbound,
            },
        );
    }

    pub(crate) fn set_token(&self, id: ConnectionId, token: TokenId) {
        if let Some(e) = self.lock().get_mut(&id) {
            e.token = Some(token);
        }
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
