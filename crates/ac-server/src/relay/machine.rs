//! One machine as the relay holds it: what it is, whether it is connected,
//! what it last listed, and which client connections receive the events of
//! which of its sessions.
//!
//! The state sits behind a plain mutex that is never held across an
//! `await`; everything pushed to a client connection under it is
//! non-blocking.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::events::{Event, EventPayload, SyncLostData};
use ac_protocol::model::{Machine, MachineStatus, Project, SessionSummary};
use ac_protocol::{MachineId, ProjectId, SessionId, Timestamp};
use tokio::sync::{Notify, watch};

use super::link::Link;
use crate::conn::outbound::{Outbound, Pushed};
use crate::hub::ConnectionId;

/// A client connection receiving a relayed session's events.
pub(crate) struct Receiver {
    pub conn: ConnectionId,
    pub out: Arc<Outbound>,
    /// The last durable `seq` it has: from its subscribe answer, then from
    /// each durable event passed to it.
    pub last_seq: u64,
}

/// What the relay knows about a machine.
pub(crate) struct State {
    pub machine: Machine,
    /// Set while connected: calls go through it.
    pub link: Option<Arc<Link>>,
    /// Its projects as last listed, each with `machine_id` set.
    pub projects: HashMap<ProjectId, Project>,
    /// Its projects that are on a machine of its own (one hop): left out,
    /// with their sessions and events.
    pub hidden: HashSet<ProjectId>,
    /// Its sessions as last listed.
    pub sessions: HashMap<SessionId, SessionSummary>,
    /// The receivers of each session's events.
    pub receivers: HashMap<SessionId, Vec<Receiver>>,
    /// Subscribes passed on and not answered yet, per session.
    pub subscribing: HashMap<SessionId, u32>,
}

/// A machine: its state, and what steers its connection task.
pub(crate) struct Handle {
    pub id: MachineId,
    state: Mutex<State>,
    /// Wakes the connection task out of its wait (`machine/connect`).
    pub wake: Notify,
    /// Set when the machine is removed or the server stops.
    pub stop: watch::Sender<bool>,
    pub task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Handle {
    pub(crate) fn new(machine: Machine) -> Arc<Self> {
        Arc::new(Self {
            id: machine.id.clone(),
            state: Mutex::new(State {
                machine,
                link: None,
                projects: HashMap::new(),
                hidden: HashSet::new(),
                sessions: HashMap::new(),
                receivers: HashMap::new(),
                subscribing: HashMap::new(),
            }),
            wake: Notify::new(),
            stop: watch::channel(false).0,
            task: Mutex::new(None),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The machine as `machine/list` returns it.
    pub(crate) fn machine(&self) -> Machine {
        self.lock().machine.clone()
    }

    /// The link, while connected.
    pub(crate) fn link(&self) -> Option<Arc<Link>> {
        let st = self.lock();
        st.link.clone().filter(|l| !l.is_closed())
    }

    /// Stops the connection task.
    pub(crate) fn shut(&self) {
        self.stop.send_replace(true);
        if let Some(t) = self
            .task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            t.abort();
        }
    }
}

impl State {
    /// Sets the status and detail; true when either changed.
    pub(crate) fn set_status(&mut self, status: MachineStatus, detail: Option<String>) -> bool {
        let detail = detail.filter(|_| status != MachineStatus::Connected);
        let changed = self.machine.status != status || self.machine.detail != detail;
        self.machine.status = status;
        self.machine.detail = detail;
        changed
    }

    /// Every receiver of every session gets `sync.lost` and the lists are
    /// emptied (the machine's subscriptions are gone).
    pub(crate) fn lose_receivers(&mut self, now: Timestamp, reason: &str) {
        for (sid, list) in self.receivers.drain() {
            let e = sync_lost(&sid, now, reason);
            for r in list {
                r.out.push_session_event(&e);
            }
        }
        self.subscribing.clear();
    }

    /// Whether a session belongs here and is not hidden.
    pub(crate) fn has_session(&self, sid: &SessionId) -> bool {
        self.sessions
            .get(sid)
            .is_some_and(|s| !self.hidden.contains(&s.project_id))
    }

    /// Passes one event of a session to its receivers. Returns true when
    /// the session has no receiver left and no subscribe on its way, so
    /// the machine can stop sending its events.
    pub(crate) fn fan_out(&mut self, e: &Event) -> bool {
        let Some(sid) = e.session_id.clone() else {
            return false;
        };
        let Some(list) = self.receivers.get_mut(&sid) else {
            return false;
        };
        if matches!(e.payload, EventPayload::SyncLost(_)) {
            // The machine dropped this server as a subscriber.
            for r in list.drain(..) {
                r.out.push_session_event(e);
            }
            self.receivers.remove(&sid);
            return false;
        }
        list.retain_mut(|r| {
            let kept = r.out.push_session_event(e) == Pushed::Queued;
            if let Some(seq) = e.seq {
                r.last_seq = r.last_seq.max(seq);
            }
            kept
        });
        if list.is_empty() {
            self.receivers.remove(&sid);
            return !self.subscribing.contains_key(&sid);
        }
        false
    }
}

pub(crate) fn sync_lost(sid: &SessionId, now: Timestamp, reason: &str) -> Event {
    Event::ephemeral(
        sid.clone(),
        now,
        EventPayload::SyncLost(SyncLostData {
            reason: Some(reason.to_owned()),
        }),
    )
}
