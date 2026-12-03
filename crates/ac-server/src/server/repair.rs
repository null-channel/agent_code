//! Which sessions and projects start-up repair may still change.
//!
//! Repair runs in the background so the server accepts connections at once
//! however many sessions the store holds. Until it has listed the sessions,
//! every session counts as pending; after that, only those it has not yet
//! looked at. Anything that loads a session from the store calls
//! [`RepairGate::wait`] first, so a session still being repaired makes its
//! caller wait instead of racing the repair or failing.
//!
//! Projects too: a session interrupted in the middle of a turn may have
//! changed its project's own configuration, and repair decides whether the
//! project stays trusted. Repair looks at those sessions first, and loading
//! a project's own configuration waits with [`RepairGate::wait_project`]
//! until repair is done with every interrupted turn of that project (until
//! it has listed the sessions, every project waits).

use std::collections::{HashMap, HashSet};

use ac_protocol::{ProjectId, SessionId};
use tokio::sync::watch;

#[derive(Debug, Default)]
struct State {
    /// Repair has listed the sessions; `pending` is complete.
    listed: bool,
    /// Repair has finished (or given up).
    done: bool,
    /// Listed sessions repair has not looked at yet.
    pending: HashSet<SessionId>,
    /// Interrupted turns repair has not looked at yet, by project.
    projects: HashMap<ProjectId, usize>,
    /// The project of each listed session in `pending` that was in a turn.
    in_turn: HashMap<SessionId, ProjectId>,
}

impl State {
    fn ready(&self, sid: &SessionId) -> bool {
        self.done || (self.listed && !self.pending.contains(sid))
    }

    fn project_ready(&self, pid: &ProjectId) -> bool {
        self.done || (self.listed && !self.projects.contains_key(pid))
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

    /// Repair has listed the sessions it will look at, and those of them
    /// that were in a turn, with their projects.
    pub(crate) fn listed(
        &self,
        sessions: impl IntoIterator<Item = SessionId>,
        in_turn: impl IntoIterator<Item = (SessionId, ProjectId)>,
    ) {
        self.tx.send_modify(|s| {
            s.pending.extend(sessions);
            for (sid, pid) in in_turn {
                *s.projects.entry(pid.clone()).or_default() += 1;
                s.in_turn.insert(sid, pid);
            }
            s.listed = true;
        });
    }

    /// Repair is done with one session.
    pub(crate) fn checked(&self, sid: &SessionId) {
        self.tx.send_if_modified(|s| {
            let removed = s.pending.remove(sid);
            if let Some(pid) = s.in_turn.remove(sid)
                && let Some(n) = s.projects.get_mut(&pid)
            {
                *n -= 1;
                if *n == 0 {
                    s.projects.remove(&pid);
                }
            }
            removed
        });
    }

    /// The projects with interrupted turns repair has not looked at yet.
    pub(crate) fn unchecked_projects(&self) -> Vec<ProjectId> {
        self.tx.borrow().projects.keys().cloned().collect()
    }

    /// Repair has finished or given up: nothing waits any more.
    pub(crate) fn finish(&self) {
        self.tx.send_modify(|s| {
            s.done = true;
            s.listed = true;
            s.pending.clear();
            s.projects.clear();
            s.in_turn.clear();
        });
    }

    /// Waits until repair will no longer change `sid`.
    pub(crate) async fn wait(&self, sid: &SessionId) {
        let mut rx = self.tx.subscribe();
        // The sender lives as long as `self`, so this only ends when ready.
        let _ = rx.wait_for(|s| s.ready(sid)).await;
    }

    /// Waits until repair is done with every interrupted turn of `pid`, so
    /// the project's trust and own configuration are settled.
    pub(crate) async fn wait_project(&self, pid: &ProjectId) {
        let mut rx = self.tx.subscribe();
        let _ = rx.wait_for(|s| s.project_ready(pid)).await;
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
        g.listed([a.clone()], []);
        assert!(!g.tx.borrow().ready(&a));
        assert!(g.tx.borrow().ready(&b), "not listed: nothing to repair");
        g.checked(&a);
        g.wait(&a).await;
        assert!(!g.tx.borrow().done);
        g.finish();
        g.wait_all().await;
        assert!(g.tx.borrow().ready(&SessionId::generate()));
    }

    #[tokio::test]
    async fn a_project_waits_for_its_interrupted_turns() {
        let g = RepairGate::new();
        let (p, q) = (ProjectId::generate(), ProjectId::generate());
        let (a, b, c) = (
            SessionId::generate(),
            SessionId::generate(),
            SessionId::generate(),
        );
        assert!(!g.tx.borrow().project_ready(&q), "not listed yet");
        g.listed(
            [a.clone(), b.clone(), c.clone()],
            [(a.clone(), p.clone()), (b.clone(), p.clone())],
        );
        assert!(g.tx.borrow().project_ready(&q), "no interrupted turn");
        assert!(!g.tx.borrow().project_ready(&p));
        g.checked(&a);
        assert!(!g.tx.borrow().project_ready(&p));
        g.checked(&c);
        assert!(!g.tx.borrow().project_ready(&p));
        assert_eq!(g.unchecked_projects(), vec![p.clone()]);
        g.checked(&b);
        g.wait_project(&p).await;
        assert!(g.unchecked_projects().is_empty());
    }
}
