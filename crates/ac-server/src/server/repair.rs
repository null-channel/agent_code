//! Which sessions start-up repair may still change.
//!
//! Repair runs in the background so the server accepts connections at once
//! however many sessions the store holds. Until it has listed the sessions,
//! every session counts as pending; after that, only those it has not yet
//! looked at. Anything that loads a session from the store calls
//! [`RepairGate::wait`] first, so a session still being repaired makes its
//! caller wait instead of racing the repair or failing.

use std::collections::HashSet;

use ac_protocol::SessionId;
use tokio::sync::watch;

#[derive(Debug, Default)]
struct State {
    /// Repair has listed the sessions; `pending` is complete.
    listed: bool,
    /// Repair has finished (or given up).
    done: bool,
    /// Listed sessions repair has not looked at yet.
    pending: HashSet<SessionId>,
}

impl State {
    fn ready(&self, sid: &SessionId) -> bool {
        self.done || (self.listed && !self.pending.contains(sid))
    }
}

/// Start-up repair's progress.
#[derive(Debug)]
pub(crate) struct RepairGate {
    tx: watch::Sender<State>,
}

impl Default for RepairGate {
    fn default() -> Self {
        Self::new()
    }
}

impl RepairGate {
    /// A gate for a repair that has not started: every session waits.
    pub(crate) fn new() -> Self {
        Self {
            tx: watch::Sender::new(State::default()),
        }
    }

    /// Repair has listed the sessions it will look at.
    pub(crate) fn listed(&self, sessions: impl IntoIterator<Item = SessionId>) {
        self.tx.send_modify(|s| {
            s.pending.extend(sessions);
            s.listed = true;
        });
    }

    /// Repair is done with one session.
    pub(crate) fn checked(&self, sid: &SessionId) {
        self.tx.send_if_modified(|s| s.pending.remove(sid));
    }

    /// Repair has finished or given up: nothing waits any more.
    pub(crate) fn finish(&self) {
        self.tx.send_modify(|s| {
            s.done = true;
            s.listed = true;
            s.pending.clear();
        });
    }

    /// Waits until repair will no longer change `sid`.
    pub(crate) async fn wait(&self, sid: &SessionId) {
        let mut rx = self.tx.subscribe();
        // The sender lives as long as `self`, so this only ends when ready.
        let _ = rx.wait_for(|s| s.ready(sid)).await;
    }

    /// Waits until repair has finished.
    pub(crate) async fn wait_all(&self) {
        let mut rx = self.tx.subscribe();
        let _ = rx.wait_for(|s| s.done).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sessions_wait_until_listed_and_checked() {
        let g = RepairGate::new();
        let (a, b) = (SessionId::generate(), SessionId::generate());
        assert!(!g.tx.borrow().ready(&a));
        g.listed([a.clone()]);
        assert!(!g.tx.borrow().ready(&a));
        assert!(g.tx.borrow().ready(&b), "not listed: nothing to repair");
        g.checked(&a);
        g.wait(&a).await;
        assert!(!g.tx.borrow().done);
        g.finish();
        g.wait_all().await;
        assert!(g.tx.borrow().ready(&SessionId::generate()));
    }
}
