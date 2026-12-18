//! `ac-driver-codex`: the driver for OpenAI Codex, through `codex
//! app-server` over stdio (kind `codex`).
//!
//! Owner: C5 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` section 5.1; `docs/architecture.md` section 8 (D8).
//!
//! Each session spawns its own `codex app-server` and speaks its JSON-RPC
//! (one JSON object per line, no `jsonrpc` member) on the child's stdin and
//! stdout. The protocol types in [`wire`] are written from the schema that
//! `codex app-server generate-json-schema` emitted for Codex CLI
//! [`CODEX_SCHEMA_VERSION`], vendored in `schema/`.
//!
//! Map of the crate:
//!
//! - [`CodexDriver`] ([`driver`]): `probe` and `open`.
//! - [`CodexSession`] ([`session`]): turns, steer, interrupt, requests,
//!   config, fork, rewind, close; a pump task turns what the app-server
//!   sends into driver events.
//! - [`transport`]: the [`Launcher`] seam that starts the app-server, so
//!   tests can drive the driver with a scripted fake.
//! - `process`: the app-server's process group, its exit, and stopping it.
//! - [`rpc`]: the JSON-RPC connection.
//! - [`items`], [`requests`], [`usage`], [`ratelimit`]: the mappings from
//!   Codex's shapes to ours.
//! - [`config`]: agent settings, permission modes, config options.
//! - [`title`]: naming a new session (Codex's own thread name, or a title
//!   request in a separate thread).

#![warn(missing_docs)]

pub mod config;
pub mod driver;
pub mod items;
pub mod probe;
mod process;
mod program;
pub mod ratelimit;
pub mod requests;
pub mod rpc;
pub mod session;
pub mod subagent_history;
pub mod title;
pub mod token;
pub mod transport;
pub mod usage;
pub mod wire;

pub use driver::{CODEX_KIND, CodexDriver};
pub use session::CodexSession;
pub use title::TitlePrices;
pub use transport::{LaunchError, LaunchSpec, Launcher, Pipes, ProcessLauncher};

/// The Codex CLI version the vendored schema and the [`wire`] types were
/// generated from.
pub const CODEX_SCHEMA_VERSION: &str = "0.173.0";
