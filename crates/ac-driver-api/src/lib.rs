//! `ac-driver-api`: the Rust side of the driver interface.
//!
//! Every agent driver implements [`Driver`] and [`DriverSession`]; the
//! server calls them and never names a driver. The serialisable half of the
//! interface (events, items, requests, open params, probe reports, errors,
//! capabilities) lives in [`ac_protocol::driver`] and [`ac_protocol::model`]
//! and is re-exported here as [`protocol`] for convenience.
//!
//! Owner: F3 (contract crate, read-only to other builders). Governed by
//! `docs/agents.md` sections 2, 3, 4 and 11.
//!
//! Map of the crate:
//!
//! - [`driver`]: the [`Driver`] and [`DriverSession`] traits and the full
//!   contract: what `open` returns versus `ready`, ordering guarantees,
//!   what the server may call when, cancellation and shutdown. Read it
//!   first.
//! - [`host`]: [`DriverHost`], the services the server offers a driver (text
//!   files and terminals in the session's workspace), with [`LocalHost`] and
//!   [`NullHost`].
//! - [`registry`]: [`DriverRegistry`], from a configured `driver = "..."`
//!   string to a driver.
//! - [`lower`]: the default lowering of user content blocks to text plus
//!   images, shared by every driver.
//! - [`emit`]: [`EventEmitter`], which sends events and refuses invalid
//!   sequences, completing stragglers when a turn ends.
//! - [`mock`]: [`MockDriver`] (kind `mock`), a deterministic scripted driver
//!   for tests of the server and clients.
//! - [`conformance`]: the event-sequence validator and the suite every
//!   driver runs in its tests.

#![warn(missing_docs)]

pub mod conformance;
pub mod driver;
pub mod emit;
pub mod host;
pub mod lower;
pub mod mock;
pub mod registry;

pub use ac_protocol::driver as protocol;
pub use driver::{Driver, DriverSession, EventSender, unsupported};
pub use emit::{EmitError, EventEmitter};
pub use host::{
    DriverHost, HostError, LocalHost, NullHost, TerminalExit, TerminalId, TerminalOutput,
    TerminalSpec,
};
pub use mock::{MOCK_KIND, MockDriver, MockSettings};
pub use registry::{DriverRegistry, RegistryError};
