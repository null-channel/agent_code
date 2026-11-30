//! The stdio bridge's own notification (clients.md section 1).
//!
//! `agentcode connect --stdio` sends `bridge/status` to the editor when its
//! connection to the server changes, so the plugin knows when to
//! resubscribe. It is not part of the server protocol.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::open_enum;

/// The bridge's notification method.
pub const BRIDGE_STATUS_METHOD: &str = "bridge/status";

/// Params of the `bridge/status` notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BridgeStatusParams {
    /// The connection state.
    pub state: BridgeState,
    /// Which server, as the bridge was told (`--server` name, URL or SSH
    /// host). Absent for the local socket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Why, for `disconnected`: a sentence for logs or a status line. Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// For `connecting`: which reconnect attempt this is, starting at 1.
    /// Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
}

open_enum! {
    /// The bridge's connection state.
    pub enum BridgeState {
        /// Connecting or reconnecting. Requests sent now wait or fail.
        Connecting = "connecting",
        /// Connected. After a reconnect the bridge has already repeated the
        /// editor's original `initialize` (adding its token); the editor
        /// calls `server/subscribe` again if it used it, and
        /// `session/subscribe` with its last `seq` per session.
        Connected = "connected",
        /// Not connected; the bridge will retry.
        Disconnected = "disconnected",
    }
}
