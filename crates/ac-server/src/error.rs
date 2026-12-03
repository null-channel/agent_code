//! Typed errors for building a server, and the mapping of internal failures
//! to JSON-RPC errors.

use ac_driver_api::protocol::DriverError;
use ac_protocol::ErrorObject;

/// Why a [`crate::Server`] could not be built or started.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// An agent names a driver kind that is not registered.
    #[error("agent `{agent}`: {source}")]
    UnknownDriver {
        /// The agent id.
        agent: String,
        /// The registry's error, listing the known kinds.
        source: ac_driver_api::RegistryError,
    },
    /// Two agents share an id.
    #[error("agent `{0}` is defined twice")]
    DuplicateAgent(String),
    /// Reading or repairing the store failed.
    #[error("store: {0}")]
    Store(#[from] ac_store::Error),
    /// A setting could not be applied (for example an invalid telemetry
    /// endpoint).
    #[error("{0}")]
    Config(String),
}

/// Maps a store failure to the JSON-RPC error a client sees.
pub(crate) fn store_error(e: ac_store::Error) -> ErrorObject {
    use ac_store::Error as E;
    match e {
        E::NotFound { id, .. } => ErrorObject::not_found(id),
        E::Conflict(m) => ErrorObject::conflict(m),
        E::ProjectInUse(p) => ErrorObject::conflict(format!(
            "project `{p}` still has sessions; delete them first"
        )),
        E::InvalidCursor(c) => {
            ErrorObject::invalid_param("cursor", format!("invalid cursor `{c}`"))
        }
        E::InvalidArgument(m) => ErrorObject::invalid_params(m),
        other => {
            tracing::error!(error = %other, "store failure");
            ErrorObject::internal(format!("store failure: {other}"))
        }
    }
}

/// Maps a driver failure to the JSON-RPC error a client sees.
pub(crate) fn driver_error(e: &DriverError) -> ErrorObject {
    e.to_error_object()
}
