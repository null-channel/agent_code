//! `machine/*`: the other computers a server relays
//! (docs/machines-and-git.md).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::MachineId;
use crate::model::{Machine, SshTarget};

/// Params of `machine/list`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineListParams {}

/// Result of `machine/list`. Not paged: the list is short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineListResult {
    /// The machines this server relays, in the order they were added. The
    /// server's own machine is not among them.
    pub machines: Vec<Machine>,
}

/// Params of `machine/add`. Needs the `admin` scope: the server will run
/// `ssh` with this host and command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineAddParams {
    /// Display name. Absent for the host. A name another machine has is
    /// `conflict`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Reach it over SSH. A host that begins with `-`, is empty or holds
    /// white space or control characters is `invalid_params`, and so is such
    /// a command. A machine with the same host and command is returned as
    /// it is instead of being added twice.
    pub ssh: SshTarget,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `machine/add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineAddResult {
    /// The machine, usually still `connecting`: the call does not wait for
    /// the connection. `machine.changed` events follow on the server feed
    /// as its status changes.
    pub machine: Machine,
}

/// Params of `machine/remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineRemoveParams {
    /// The machine to stop relaying. Its connection is closed and its
    /// projects and sessions leave this server's lists; nothing on that
    /// machine changes. An unknown machine is `not_found`.
    pub machine_id: MachineId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `machine/remove`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineRemoveResult {}

/// Params of `machine/connect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineConnectParams {
    /// The machine to try again now, instead of waiting for the server's
    /// next attempt. Does nothing for one that is connected or connecting.
    /// An unknown machine is `not_found`.
    pub machine_id: MachineId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `machine/connect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineConnectResult {
    /// The machine as it is when the call returns; the call does not wait
    /// for the connection.
    pub machine: Machine,
}
