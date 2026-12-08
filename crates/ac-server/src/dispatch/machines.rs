//! `machine/*`: the other machines this server relays
//! (docs/machines-and-git.md section 3).
//!
//! Not built yet. Work package M1 owns this file. Until then the list is
//! empty and the other calls answer as a server without them would.

use ac_protocol::ErrorObject;
use ac_protocol::methods::{
    MachineAddParams, MachineConnectParams, MachineListResult, MachineRemoveParams, names,
};

use super::{Ctx, Reply, ok};

pub(super) async fn list(_ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    ok(MachineListResult {
        machines: Vec::new(),
    })
}

pub(super) async fn add(_ctx: &mut Ctx<'_>, _p: MachineAddParams) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::MACHINE_ADD))
}

pub(super) async fn remove(
    _ctx: &mut Ctx<'_>,
    _p: MachineRemoveParams,
) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::MACHINE_REMOVE))
}

pub(super) async fn connect(
    _ctx: &mut Ctx<'_>,
    _p: MachineConnectParams,
) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::MACHINE_CONNECT))
}
