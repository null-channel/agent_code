//! `ac-driver-acp`: the driver for any agent that speaks the Agent Client
//! Protocol (ACP) version 1 over stdio. Kind `acp`.
//!
//! The server is the ACP client. [`AcpDriver`] spawns the agent's `command`
//! (from the agent settings, see [`AcpSettings`]), runs `initialize`,
//! signs in when the agent asks and offers a method that needs no secret
//! from us, and opens the session with `session/new`, `session/resume` or
//! `session/load`. [`AcpSession`] maps the rest:
//!
//! - `session/prompt` and `session/cancel` for turns;
//! - `session/update` into items, deltas, usage and config changes
//!   ([`updates`](crate) module docs);
//! - `session/request_permission` and form `elicitation/create` into
//!   permission and question requests;
//! - `fs/*` and `terminal/*` served through the session's
//!   [`DriverHost`](ac_driver_api::DriverHost);
//! - `session/set_config_option` (or `session/set_mode` for agents that
//!   offer only modes) for `set_config`.
//!
//! Capabilities come from what the agent advertises at `initialize` and in
//! its session config, never assumed. See the crate README for the mapping
//! tables and the `_meta.agentcode.usage` extension.
//!
//! Owner: C8. Governed by `docs/agents.md` section 5.3.
//!
//! Targets `agent-client-protocol` 5.6.1 (schema 1.22.0), ACP protocol
//! version 1, with no unstable features.

#![warn(missing_docs)]

mod config;
mod connect;
mod convert;
mod driver;
mod elicit;
mod host;
mod probe;
mod process;
mod program;
mod pump;
mod requests;
mod rpc;
mod session;
mod settings;
mod shown;
mod state;
mod tools;
mod turn;
mod updates;
mod usage;

pub use config::DEFAULT_PERMISSION_TABLE;
pub use connect::{AgentConnector, AgentHandle, AgentIo, Launch, ProcessConnector};
pub use driver::AcpDriver;
pub use session::AcpSession;
pub use settings::AcpSettings;
pub use usage::{META_KEY, declares_per_turn, meta_tokens};

/// The driver kind, as written in config: `driver = "acp"`.
pub const KIND: &str = "acp";
