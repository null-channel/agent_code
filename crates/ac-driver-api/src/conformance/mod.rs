//! The conformance kit (agents.md section 11).
//!
//! Two parts, both usable from any driver crate's tests:
//!
//! - [`Validator`] and [`check_events`]: check one session's
//!   [`DriverEvent`](ac_protocol::driver::DriverEvent) sequence (live, or
//!   recorded in a transcript) against every rule in [`crate::driver`] and
//!   report each [`Violation`] with its [`Rule`].
//! - [`run_suite`]: drives any [`Driver`](crate::Driver) through scenarios
//!   (open, turns, interrupt, requests, each capability, unsupported
//!   methods, config, close) and validates every session. What the driver
//!   under test can be made to do is given in [`SuiteConfig`] as prompts
//!   (triggers), so a real harness driver can run it against a fake harness
//!   or recorded transcripts.
//!
//! ```no_run
//! # async fn demo(driver: &dyn ac_driver_api::Driver, open: ac_protocol::driver::OpenParams) {
//! use ac_driver_api::conformance::{SuiteConfig, run_suite};
//! use ac_protocol::model::ContentBlock;
//!
//! let mut config = SuiteConfig::new(open, vec![ContentBlock::text("say hi")]);
//! config.long = Some(vec![ContentBlock::text("count to a million")]);
//! run_suite(driver, &config).await.assert_ok();
//! # }
//! ```

mod caps;
mod rules;
mod run;
mod suite;
mod title;
mod usage;
mod validator;

pub use rules::{Rule, Violation};
pub use run::{CaseReport, Outcome, SuiteConfig, SuiteReport};
pub use suite::run_suite;
pub use validator::{Validator, check_events};
