//! `machine/*`: the other machines this server relays
//! (docs/machines-and-git.md section 3). The work is the relay's.

use ac_protocol::ErrorObject;
use ac_protocol::methods::{
    MachineAddParams, MachineAddResult, MachineConnectParams, MachineConnectResult,
    MachineListResult, MachineRemoveParams, MachineRemoveResult,
};

use super::{Ctx, Reply, ok};
use crate::relay::machines;

pub(super) async fn list(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    ok(MachineListResult {
        machines: machines::list(ctx.shared),
    })
}

pub(super) async fn add(ctx: &mut Ctx<'_>, p: MachineAddParams) -> Result<Reply, ErrorObject> {
    let machine = machines::add(ctx.shared, p).await?;
    ok(MachineAddResult { machine })
}

pub(super) async fn remove(
    ctx: &mut Ctx<'_>,
    p: MachineRemoveParams,
) -> Result<Reply, ErrorObject> {
    machines::remove(ctx.shared, &p.machine_id).await?;
    ok(MachineRemoveResult {})
}

pub(super) async fn connect(
    ctx: &mut Ctx<'_>,
    p: MachineConnectParams,
) -> Result<Reply, ErrorObject> {
    let machine = machines::connect(ctx.shared, &p.machine_id)?;
    ok(MachineConnectResult { machine })
}
