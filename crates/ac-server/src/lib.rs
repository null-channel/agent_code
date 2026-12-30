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
//! back through a [`Connection`]. Workspace, usage accounting, telemetry
//! and the clock are seams ([`services`]) with defaults; the real ones (git
//! checkpoints, catalog cost estimates, opt-in telemetry) are wired in by
//! [`launch::ServerSetup`], the entry point the command-line program calls
//! with loaded configuration.
//!
//! # Map
//!
//! - [`config`]: [`ServerConfig`], [`Limits`], [`AgentDefinition`], and
//!   loading `config.toml` and agent files; reading a project's own
//!   `.agentcode/` files (loaded only for a trusted project, for that
//!   project only: `server::projects`, `server::session_agent`).
//! - [`launch`]: [`launch::ServerSetup`], a ready server from configuration.
//! - [`services`]: the seams, their defaults and the real implementations.
//! - `conn`: the connection API and each connection's bounded outbound
//!   queue (delta merging, `sync.lost`).
//! - `dispatch`: handshake, scopes, idempotency, and one handler per
//!   method.
//! - `hub`: live actors and the server-wide feed.
//! - `maintenance`: store pruning and token checks on a timer.
//! - `actor`: one task per live session, owning its driver session.
//! - [`testing`]: test support (a server on the mock driver and an
//!   in-memory store, and an in-process client).

pub mod config;
pub mod launch;
pub mod local_models;
pub mod sandbox;
pub mod services;
pub mod testing;
pub mod vault;

mod actor;
mod conn;
mod db;
mod dispatch;
mod error;
mod fit;
mod hub;
mod maintenance;
mod probes;
#[cfg(server_profiling)]
mod profile;
mod questions;
pub mod relay;
mod secrets;
mod server;
mod workflows;

pub use config::{AgentDefinition, Limits, ServerConfig};
pub use conn::{Connection, ConnectionClosed, ConnectionRx, ConnectionTx, PeerInfo};
pub use error::ServerError;
pub use hub::ConnectionId;
pub use secrets::TOKEN_PREFIX;
pub use server::{Server, ServerBuilder};
pub use services::{
    CatalogUsage, Clock, NoWorkspace, NoopObserver, Observer, Services, SystemClock, TelemetryOff,
    TelemetryService, UsageService, WorkspaceCtx, WorkspaceError, WorkspaceService,
};
