//! The commands that talk to a running server over the protocol. None of
//! them opens the database.

pub mod auth;
pub mod create;
pub mod doctor;
pub mod list;
pub mod machines;
pub mod models;
pub mod preview;
pub mod projects;
pub mod push;
pub mod run;
pub mod service;
pub mod setup;
pub mod stop;
pub mod telemetry;
pub mod usage;
mod when;

use std::time::Duration;

use ac_client::{CallOptions, Client};
use ac_protocol::methods::ServerCapabilities;

use crate::cli::Global;
use crate::error::CliResult;
use crate::paths::Dirs;
use crate::remote::{self, Target};

/// What every command gets.
#[derive(Debug, Clone)]
pub struct Ctx {
    /// The shared flags.
    pub global: Global,
    /// Directories.
    pub dirs: Dirs,
}

impl Ctx {
    /// True for `--json`.
    pub fn json(&self) -> bool {
        self.global.json
    }

    /// The server the flags name; a local server may be started.
    pub fn target(&self) -> CliResult<Target> {
        remote::target::resolve(&self.global, &self.dirs, true)
    }

    /// A connected client.
    pub async fn client(&self) -> CliResult<Client> {
        let target = self.target()?;
        remote::client(&target, &self.dirs).await
    }
}

/// How long a call that does real work on a computer may take (a clone, a
/// push, a pull request): no practical limit. The server keeps its own
/// time limits on what it runs.
const NO_TIME_LIMIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Call options for a call that may take minutes.
pub fn without_time_limit() -> CallOptions {
    CallOptions {
        timeout: Some(NO_TIME_LIMIT),
        idempotency_key: None,
    }
}

/// What the server said it can do when it was connected (`initialize`).
pub fn capabilities(client: &Client) -> ServerCapabilities {
    client
        .handshake()
        .map(|h| h.initialize.capabilities.clone())
        .unwrap_or_default()
}

/// The server's own name, as it gave it when connected.
pub fn server_name(client: &Client) -> Option<String> {
    client.handshake().map(|h| h.initialize.server.name.clone())
}
