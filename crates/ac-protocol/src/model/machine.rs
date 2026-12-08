//! Other computers a server relays (`machine/*`,
//! docs/machines-and-git.md).
//!
//! A server can keep connections to the agentcode servers on other
//! computers and present their projects and sessions beside its own, so a
//! client attached to one server sees the work on all of them. Such a
//! computer is a [`Machine`]. The server's own computer is not in the list
//! and has no [`MachineId`]: wherever a `machine_id` is optional, absent
//! means here.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::MachineId;
use crate::methods::{ServerCapabilities, ServerIdentity};
use crate::open_enum;
use crate::timestamp::Timestamp;

/// Another computer whose server this server relays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Machine {
    /// The machine's id on this server.
    pub id: MachineId,
    /// Display name; defaults to the host it is reached at.
    pub name: String,
    /// How its server is reached.
    pub target: MachineTarget,
    /// Whether its server can be reached now.
    pub status: MachineStatus,
    /// Why it is not connected, in a sentence, when the reason is known
    /// (for example the end of what `ssh` printed). Absent while connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Who its server is, from the last successful handshake. Absent until
    /// the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerIdentity>,
    /// Its server's optional features, from the last successful handshake
    /// (for example whether it can create a project from a repository).
    /// Absent until the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ServerCapabilities>,
    /// When it was added.
    pub created_at: Timestamp,
}

/// How a machine's server is reached. Exactly one member is set. More ways
/// may be added; a reader that finds none it knows shows the machine and
/// leaves the target alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineTarget {
    /// Over SSH: the relaying server runs `ssh <host> <command> connect
    /// --stdio` and speaks the protocol through it, as `agentcode --ssh`
    /// does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshTarget>,
}

/// A machine reached over SSH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SshTarget {
    /// The host as `ssh` understands it: a name from `~/.ssh/config`, a
    /// host name or `user@host`. It may not begin with `-` or hold white
    /// space or control characters.
    pub host: String,
    /// The `agentcode` program on that machine. Absent for `agentcode` on
    /// the remote `PATH`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

open_enum! {
    /// Whether a machine's server can be reached.
    pub enum MachineStatus {
        /// A connection is being made, for the first time or again after a
        /// loss.
        Connecting = "connecting",
        /// Connected: its projects and sessions are current and calls reach
        /// it.
        Connected = "connected",
        /// Not connected and not about to be: the last attempt failed in a
        /// way that will not heal by itself (`detail` says how), or the
        /// server is waiting before it tries again. Calls for it fail with
        /// `unavailable`.
        Disconnected = "disconnected",
    }
}
