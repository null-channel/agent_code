//! Other machines' servers, relayed: their projects and sessions listed
//! beside this server's own, and calls for them passed on
//! (docs/machines-and-git.md section 3).
//!
//! - `saved`, the machines and the project order, kept as settings.
//! - `connector`, how a machine is reached (`ssh`, or a test's own).
//! - `supervisor`, one task per machine: connect, handshake, list,
//!   reconnect with backoff.
//! - `link` and `reader`, the connection as a client, read by one task in
//!   arrival order.
//! - `machine`, what is known about a machine, and who receives its
//!   sessions' events.
//! - `feed`, its server feed, republished here.
//! - `route`, which calls go to a machine.
//! - `order` and `sessions`, the merged `project/list`, its order, and the
//!   chained `session/list`.
//! - `machines`, the `machine/*` calls.

pub(crate) mod connector;
mod feed;
mod link;
mod machine;
pub(crate) mod machines;
pub(crate) mod order;
mod reader;
pub(crate) mod route;
mod saved;
pub(crate) mod sessions;
mod supervisor;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::model::{Machine, MachineStatus};
use ac_protocol::{MachineId, ProjectId, SessionId};

pub use connector::{MachineConnector, MachineTransport, NoConnector, SshConnector};
use machine::Handle;

use crate::hub::ConnectionId;
use crate::server::Shared;

/// Whether this server relays other machines (`capabilities.machines`).
pub(crate) fn enabled() -> bool {
    true
}

/// The relay's state, a field of the server's shared state.
pub(crate) struct Relay {
    connector: Arc<dyn MachineConnector>,
    machines: Mutex<Vec<Arc<Handle>>>,
    order: Mutex<Vec<ProjectId>>,
    /// Taken by `machine/add` and `machine/remove`.
    changes: tokio::sync::Mutex<()>,
}

impl Relay {
    pub(crate) fn new(connector: Arc<dyn MachineConnector>) -> Self {
        Self {
            connector,
            machines: Mutex::new(Vec::new()),
            order: Mutex::new(Vec::new()),
            changes: tokio::sync::Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Arc<Handle>>> {
        self.machines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn connector(&self) -> Arc<dyn MachineConnector> {
        self.connector.clone()
    }

    /// The machines, in the order they were added.
    pub(crate) fn handles(&self) -> Vec<Arc<Handle>> {
        self.lock().clone()
    }

    pub(crate) fn get(&self, id: &str) -> Option<Arc<Handle>> {
        self.lock().iter().find(|h| h.id.as_str() == id).cloned()
    }

    /// True when there is at least one machine: lists are merged then.
    pub(crate) fn is_active(&self) -> bool {
        !self.lock().is_empty()
    }

    pub(crate) fn order(&self) -> Vec<ProjectId> {
        self.order
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_order(&self, order: Vec<ProjectId>) {
        *self.order.lock().unwrap_or_else(PoisonError::into_inner) = order;
    }

    /// The machine a relayed session is on, by what was listed.
    pub(crate) fn machine_of_session(&self, sid: &SessionId) -> Option<Arc<Handle>> {
        self.lock()
            .iter()
            .find(|h| h.lock().has_session(sid))
            .cloned()
    }

    /// The machine a relayed project is on.
    pub(crate) fn machine_of_project(&self, pid: &ProjectId) -> Option<Arc<Handle>> {
        self.lock()
            .iter()
            .find(|h| h.lock().projects.contains_key(pid))
            .cloned()
    }

    /// A client connection closed: it no longer receives any relayed
    /// session's events, and a machine is told to stop sending those of a
    /// session nobody else receives.
    pub(crate) fn connection_closed(&self, conn: ConnectionId) {
        for h in self.handles() {
            let idle: Vec<SessionId> = {
                let mut st = h.lock();
                let mut emptied = Vec::new();
                st.receivers.retain(|sid, list| {
                    list.retain(|r| r.conn != conn);
                    if list.is_empty() {
                        emptied.push(sid.clone());
                    }
                    !list.is_empty()
                });
                emptied.retain(|sid| !st.subscribing.contains_key(sid));
                emptied
            };
            if let Some(link) = h.link() {
                for sid in &idle {
                    reader::unsubscribe(&link, sid);
                }
            }
        }
    }

    /// How many connections receive a relayed session's events.
    pub(crate) fn receivers_of(&self, sid: &SessionId) -> usize {
        self.handles()
            .iter()
            .map(|h| h.lock().receivers.get(sid).map_or(0, Vec::len))
            .sum()
    }

    fn push(&self, h: Arc<Handle>) {
        self.lock().push(h);
    }

    fn remove(&self, id: &MachineId) -> Option<Arc<Handle>> {
        let mut list = self.lock();
        let pos = list.iter().position(|h| &h.id == id)?;
        Some(list.remove(pos))
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        for h in self
            .machines
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            h.shut();
        }
    }
}

/// Loads the machines and the project order, and starts a connection to
/// each machine. A store that cannot be read is logged; the server works
/// without machines then.
pub(crate) async fn start(shared: &Arc<Shared>) {
    match saved::load_order(&shared.db).await {
        Ok(order) => shared.relay.set_order(order),
        Err(e) => tracing::warn!(error = %e.message, "reading the project order failed"),
    }
    let saved = match saved::load_machines(&shared.db).await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(error = %e.message, "reading the machines failed");
            return;
        }
    };
    for m in saved {
        let handle = Handle::new(new_machine(m));
        shared.relay.push(handle.clone());
        supervisor::spawn(shared, &handle);
    }
}

fn new_machine(m: saved::SavedMachine) -> Machine {
    Machine {
        id: m.id,
        name: m.name,
        target: m.target,
        status: MachineStatus::Connecting,
        detail: None,
        server: None,
        capabilities: None,
        created_at: m.created_at,
    }
}
