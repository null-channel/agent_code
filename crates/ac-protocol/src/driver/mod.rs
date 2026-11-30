//! The serialisable half of the driver interface (agents.md sections 2, 3
//! and 6), shared by in-process and out-of-process drivers.
//!
//! The Rust `Driver` and `DriverSession` traits live in `ac-driver-api`;
//! they are built on these types. Driver events and calls use driver-local
//! ids (plain strings the driver chooses), never server ids. Item, request
//! and usage bodies are the same types as on the client protocol.

pub mod error;
pub mod events;
pub mod methods;
pub mod types;

pub use error::{DriverError, DriverErrorCode};
pub use events::*;
pub use methods::{
    DRIVER_EVENT_METHOD, DRIVER_METHODS, DRIVER_PROTOCOL_VERSION, DriverAck, DriverCall,
    DriverEventParams, DriverForkParams, DriverForkResult, DriverInitializeParams,
    DriverInitializeResult, DriverMethodInfo, DriverOpenParams, DriverOpenResult,
    DriverProbeParams, DriverResolveParams, DriverRewindParams, DriverSessionParams,
    DriverSetConfigParams, DriverSetConfigResult, DriverShutdownParams, DriverTurnInputParams,
    HostInfo,
};
pub use types::*;

/// The resolution of a request: the same type as on the client protocol.
pub use crate::model::Resolution;
