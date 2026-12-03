//! `ac-server`: the hub, session actors, method dispatch and sync.
//!
//! Owner: C1 (phase 1), then A1 (phase 2), see `docs/build-plan.md`.
//! Governed by `docs/architecture.md` sections 4, 6 and 7, `docs/protocol.md`
//! and `docs/agents.md` sections 2 to 4 and 10.
//!
//! # Using it
//!
//! ```no_run
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! use std::sync::Arc;
//! use ac_server::{AgentDefinition, PeerInfo, Server};
//!
//! let store = ac_store::Store::open_in_memory().await?;
//! let registry = ac_driver_api::DriverRegistry::new()
//!     .with(Arc::new(ac_driver_api::MockDriver::new()))?;
//! let server = Server::builder(store, registry)
//!     .agent(AgentDefinition::new("mock", "mock", "Mock"))
//!     .start()
//!     .await?;
//! let mut conn = server.connect(PeerInfo::trusted_local());
//! conn.send_line(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"client":{"name":"x","version":"1","kind":"cli"}}}"#).await?;
//! let reply = conn.recv().await;
//! # let _ = reply; Ok(()) }
//! ```
//!
//! This crate opens no sockets: a transport turns bytes into messages and
//! back through a [`Connection`]. Workspace, cost estimates, telemetry and
//! the clock are seams ([`services`]) with complete defaults, so a later
//! package plugs the real ones in with [`ServerBuilder`].
//!
//! # Map
//!
//! - [`config`]: [`ServerConfig`], [`Limits`], [`AgentDefinition`].
//! - [`services`]: the seams and their defaults.
//! - `conn`: the connection API and each connection's bounded outbound
//!   queue (delta merging, `sync.lost`).
//! - `dispatch`: handshake, scopes, idempotency, and one handler per
//!   method.
//! - `hub`: live actors and the server-wide feed.
//! - `actor`: one task per live session, owning its driver session.
//! - [`testing`]: test support (a server on the mock driver and an
//!   in-memory store, and an in-process client).

pub mod config;
pub mod services;
pub mod testing;

mod actor;
mod conn;
mod db;
mod dispatch;
mod error;
mod fit;
mod hub;
mod secrets;
mod server;

pub use config::{AgentDefinition, Limits, ServerConfig};
pub use conn::{Connection, ConnectionClosed, ConnectionRx, ConnectionTx, PeerInfo};
pub use error::ServerError;
pub use hub::ConnectionId;
pub use secrets::TOKEN_PREFIX;
pub use server::{Server, ServerBuilder};
pub use services::{
    Clock, CostEstimator, NoCostEstimates, NoWorkspace, NoopObserver, Observer, Services,
    SystemClock, TelemetryOff, TelemetryService, WorkspaceCtx, WorkspaceError, WorkspaceService,
};
