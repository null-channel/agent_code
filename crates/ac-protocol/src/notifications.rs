//! The notification table: every notification method on the three channels.

use serde::Serialize;

/// One notification method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct NotificationInfo {
    /// The method name.
    pub name: &'static str,
    /// Who sends it: `server_to_client`, `bridge_to_client` or
    /// `driver_to_host`.
    pub direction: &'static str,
    /// The params type name (also its JSON Schema definition name).
    pub params: &'static str,
}

/// Every notification method.
pub const NOTIFICATIONS: &[NotificationInfo] = &[
    NotificationInfo {
        name: crate::events::EVENT_METHOD,
        direction: "server_to_client",
        params: "Event",
    },
    NotificationInfo {
        name: crate::bridge::BRIDGE_STATUS_METHOD,
        direction: "bridge_to_client",
        params: "BridgeStatusParams",
    },
    NotificationInfo {
        name: crate::driver::DRIVER_EVENT_METHOD,
        direction: "driver_to_host",
        params: "DriverEventParams",
    },
];
