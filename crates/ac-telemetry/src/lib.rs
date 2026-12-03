//! `ac-telemetry`: opt-in telemetry: counters, daily report, preview and
//! local log. This crate is the sender only; the receiving service is a
//! separate project and not in this repository.
//!
//! Owner: C10 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/metrics.md` section 2; `docs/architecture.md`
//! principle 1 and section 11 (O3).
//!
//! # Behaviour
//!
//! - Off by default. While off, [`Telemetry::increment`] returns at once and
//!   nothing is stored; switching on or off clears all counters.
//! - `DO_NOT_TRACK` or `AGENTCODE_TELEMETRY=off` ([`EnvOverride`]) force it
//!   off whatever the setting says.
//! - At most one report per day, covering the previous UTC day, sent by
//!   [`Telemetry::tick`] (run every hour by [`Telemetry::run`]). A failed send
//!   waits [`TelemetryConfig::retry_after`] before the next attempt.
//! - The endpoint comes from config with a build-time default
//!   ([`BUILD_DEFAULT_ENDPOINT`]) that may be empty. With no endpoint nothing
//!   is sent; [`Telemetry::preview`] still works.
//! - Every sent report is appended to the local log ([`Telemetry::log`]).
//!
//! # What a report can contain
//!
//! [`Report`] is the only thing ever sent. Other crates feed it through the
//! closed [`Counter`] enum; driver kinds outside the built-in set count as
//! `other`. The test `tests/no_free_strings.rs` walks the report's JSON
//! Schema with [`check_closed_schema`] and fails on any free-form string;
//! `telemetry-fields.md` is generated from the doc comments by
//! [`fields_markdown`] and a test fails when it is stale.
//!
//! # Wiring (for the server)
//!
//! ```ignore
//! let t = Telemetry::open(store, TelemetryConfig::with_endpoint_setting(cfg)?, EnvOverride::from_env()).await?;
//! tokio::spawn(t.clone().run());
//! t.increment(Counter::session_started(&driver_kind)).await;
//! ```

mod clock;
mod config;
mod counter;
mod error;
mod fields;
mod report;
mod schema_check;
mod telemetry;
mod transport;

pub use clock::{Clock, SystemClock, TokioClock};
pub use config::{
    BUILD_DEFAULT_ENDPOINT, EnvOverride, ForcedOffBy, TelemetryConfig, parse_endpoint,
};
pub use counter::{ClientBucket, Counter, DriverBucket, ErrorClass, Feature};
pub use error::{Error, Result, SendError};
pub use fields::fields_markdown;
pub use report::{
    Arch, ClientCounts, DAY_PATTERN, DriverCounts, ErrorCounts, FeatureCounts, INSTALL_ID_PATTERN,
    InstallId, Os, REPORT_SCHEMA_VERSION, Report, ReportDay, VERSION_PATTERN, Version,
};
pub use schema_check::{ALLOWED_FORMATS, Violation, check_closed_schema};
pub use telemetry::{LAST_REPORTED_DAY, MIN_CHECK_INTERVAL, SendOutcome, Telemetry};
pub use transport::{HttpTransport, Transport};
