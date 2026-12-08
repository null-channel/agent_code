//! `machine/list`, `machine/add`, `machine/remove` and `machine/connect`.

use std::sync::Arc;

use ac_protocol::methods::MachineAddParams;
use ac_protocol::model::{Machine, MachineStatus, MachineTarget};
use ac_protocol::{ErrorObject, MachineId};

use super::machine::Handle;
use super::saved::{self, SavedMachine};
use super::supervisor;
use crate::server::Shared;

pub(crate) fn list(shared: &Shared) -> Vec<Machine> {
    shared.relay.handles().iter().map(|h| h.machine()).collect()
}

fn saved_of(handles: &[Arc<Handle>]) -> Vec<SavedMachine> {
    handles
        .iter()
        .map(|h| {
            let m = h.machine();
            SavedMachine {
                id: m.id,
                name: m.name,
                target: m.target,
                created_at: m.created_at,
            }
        })
        .collect()
}

/// Adds a machine and starts connecting to it; a machine with the same
/// host and command is returned instead.
pub(crate) async fn add(shared: &Arc<Shared>, p: MachineAddParams) -> Result<Machine, ErrorObject> {
    let target = saved::check_target(&p.ssh)?;
    let name = p
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| target.host.clone());
    let _turn = shared.relay.changes.lock().await;
    let handles = shared.relay.handles();
    if let Some(same) = handles
        .iter()
        .find(|h| h.machine().target.ssh.as_ref() == Some(&target))
    {
        return Ok(same.machine());
    }
    if handles.iter().any(|h| h.machine().name == name) {
        return Err(ErrorObject::conflict(format!(
            "another machine is already called `{name}`"
        )));
    }
    let machine = Machine {
        id: MachineId::generate(),
        name,
        target: MachineTarget { ssh: Some(target) },
        status: MachineStatus::Connecting,
        detail: None,
        server: None,
        capabilities: None,
        created_at: shared.now(),
    };
    let handle = Handle::new(machine.clone());
    let mut all = handles;
    all.push(handle.clone());
    saved::save_machines(&shared.db, saved_of(&all)).await?;
    shared.relay.push(handle.clone());
    supervisor::announce(shared, &handle, false);
    supervisor::spawn(shared, &handle);
    Ok(machine)
}

/// Stops relaying a machine: its connection is closed, receivers of its
/// sessions get `sync.lost`, and its projects and sessions leave the lists.
pub(crate) async fn remove(shared: &Arc<Shared>, id: &MachineId) -> Result<(), ErrorObject> {
    let _turn = shared.relay.changes.lock().await;
    let handles = shared.relay.handles();
    if !handles.iter().any(|h| &h.id == id) {
        return Err(ErrorObject::not_found(id.as_str()));
    }
    let rest: Vec<Arc<Handle>> = handles.into_iter().filter(|h| &h.id != id).collect();
    saved::save_machines(&shared.db, saved_of(&rest)).await?;
    let Some(handle) = shared.relay.remove(id) else {
        return Ok(());
    };
    handle.shut();
    {
        let mut st = handle.lock();
        if let Some(l) = st.link.take() {
            l.close();
        }
        st.lose_receivers(shared.now(), "the machine was removed");
    }
    supervisor::announce(shared, &handle, true);
    Ok(())
}

/// Tries a machine that is not connected again now.
pub(crate) fn connect(shared: &Shared, id: &MachineId) -> Result<Machine, ErrorObject> {
    let handle = shared
        .relay
        .get(id.as_str())
        .ok_or_else(|| ErrorObject::not_found(id.as_str()))?;
    let waiting = {
        let mut st = handle.lock();
        let waiting = st.machine.status == MachineStatus::Disconnected;
        if waiting {
            let detail = st.machine.detail.clone();
            st.set_status(MachineStatus::Connecting, detail);
        }
        waiting
    };
    if waiting {
        supervisor::announce(shared, &handle, false);
        handle.wake.notify_one();
    }
    Ok(handle.machine())
}
