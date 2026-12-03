//! Per-session facts the server keeps in memory across actor restarts
//! (within one process) because the store has no place for them.
//!
//! CONTRACT: `ac-store` stores neither the driver's turn ids nor its request
//! ids. Without them, `session/fork` at a given turn, a conversation rewind
//! and answering a resumable request need the driver-local ids, which are
//! kept here and lost when the server process restarts. See the report's
//! "contract changes needed".

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::model::NoticeItem;
use ac_protocol::{RequestId, SessionId, TurnId};

/// What the server remembers about one session outside the store.
#[derive(Debug, Default, Clone)]
pub(crate) struct SessionNotes {
    /// Driver-local turn ids by server turn id.
    pub driver_turns: HashMap<TurnId, String>,
    /// Driver-local request ids by server request id.
    pub driver_requests: HashMap<RequestId, String>,
    /// Notices to record (and show the agent) when the next turn starts,
    /// such as `files_reverted`.
    pub pending_notices: Vec<NoticeItem>,
}

/// Notes for every session this process has touched.
#[derive(Default)]
pub(crate) struct SessionMemory {
    notes: Mutex<HashMap<SessionId, Arc<Mutex<SessionNotes>>>>,
}

impl SessionMemory {
    /// The notes of a session, created empty on first use.
    pub(crate) fn get(&self, sid: &SessionId) -> Arc<Mutex<SessionNotes>> {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(sid.clone())
            .or_default()
            .clone()
    }

    /// Forgets a deleted session.
    pub(crate) fn remove(&self, sid: &SessionId) {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(sid);
    }
}

/// Locks a session's notes.
pub(crate) fn lock(notes: &Mutex<SessionNotes>) -> MutexGuard<'_, SessionNotes> {
    notes.lock().unwrap_or_else(PoisonError::into_inner)
}
