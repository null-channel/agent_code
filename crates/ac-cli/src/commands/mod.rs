//! The commands that talk to a running server over the protocol. None of
//! them opens the database.

pub mod auth;
pub mod doctor;
pub mod list;
pub mod models;
pub mod preview;
pub mod projects;
pub mod run;
pub mod service;
pub mod setup;
pub mod stop;
pub mod telemetry;
pub mod usage;
mod when;

use ac_client::Client;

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
