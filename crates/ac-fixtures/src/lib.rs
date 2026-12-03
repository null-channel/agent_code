//! `ac-fixtures`: protocol transcripts recorded from the real server, the
//! expected client views derived from them, and a stdio replayer.
//!
//! Owner: F5 (see `docs/build-plan.md` section 4 and `AGENTS.md`).
//!
//! # Pieces
//!
//! - [`recorder`]: runs `ac_server::testing::TestServer` (mock driver,
//!   in-memory store) on a paused clock, drives it through recording
//!   clients and logs every message in both directions.
//! - [`normalize`]: rewrites random identifiers and wall-clock timestamps
//!   to stable values, so a transcript is the same on every run.
//! - [`scenarios`]: what each transcript shows.
//! - [`format`]: the transcript format ([`Transcript`], [`Record`]).
//! - [`view`]: the expected views, computed by feeding a transcript's
//!   server messages through `ac_client::SessionMirror`.
//! - [`schema`] and [`typed`]: checks that every message matches the
//!   generated JSON Schema and parses into the `ac-protocol` types.
//! - [`replay`]: plays one client's side of a transcript over stdio, as a
//!   stand-in for the bridge (binary `ac-fixtures-replay`).
//! - [`generate`]: writes `fixtures/` and checks it is current (binary
//!   `ac-fixtures-gen`, wired into `just gen` and `just gen-check`).
//!
//! `fixtures/README.md` documents the format and how a client test uses it.

pub mod canon;
pub mod format;
pub mod generate;
pub mod normalize;
pub mod pacing;
pub mod recorder;
pub mod replay;
pub mod scenarios;
pub mod schema;
pub mod typed;
pub mod view;

pub use format::{
    ClientLabel, Direction, FORMAT_VERSION, FormatError, Header, Mark, MarkKind, MessageRecord,
    Record, Transcript,
};
pub use generate::{fixtures_dir, schema_dir};
pub use recorder::FixtureError;
pub use replay::{Pace, ReplayEnd, ReplayError, ReplayOptions, replay};
pub use schema::SchemaError;
pub use view::{ClientView, ViewFile, views};

/// Why [`load`] failed.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: std::path::PathBuf,
        /// The error.
        source: std::io::Error,
    },
    /// The file is not a transcript.
    #[error("{path}: {source}")]
    Format {
        /// The file.
        path: std::path::PathBuf,
        /// The error.
        source: FormatError,
    },
}

/// Loads a transcript by scenario name from a fixtures directory, or from a
/// path when `name_or_path` names an existing file.
pub fn load(dir: &std::path::Path, name_or_path: &str) -> Result<Transcript, LoadError> {
    let as_path = std::path::Path::new(name_or_path);
    let path = if as_path.is_file() {
        as_path.to_path_buf()
    } else {
        dir.join(format!("{name_or_path}.jsonl"))
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(source) => return Err(LoadError::Io { path, source }),
    };
    Transcript::parse(&text).map_err(|source| LoadError::Format { path, source })
}
