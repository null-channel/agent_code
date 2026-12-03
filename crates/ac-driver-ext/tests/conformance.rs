//! The ac-driver-api conformance suite, run through the host against the
//! Node fixture driver.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
use common::{driver, open_params, settings, text};
use serde_json::{Value, json};

fn config(extra: Value) -> SuiteConfig {
    let mut cfg = SuiteConfig::new(open_params(settings(&[], extra)), text("hello"));
    cfg.long = Some(text("long"));
    cfg.permission = Some(text("permission"));
    cfg.question = Some(text("question"));
    cfg
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_fixture_passes_the_suite_through_the_host() {
    let d = driver();
    let report = run_suite(&d, &config(json!({}))).await;
    report.assert_ok();
    // Nothing skipped: every trigger and the capabilities the fixture
    // declares are exercised; the undeclared ones are checked as
    // `unsupported`.
    assert!(
        report.cases.iter().all(|c| c.outcome == Outcome::Passed),
        "{report}"
    );
    // Every session shared one process.
    assert_eq!(d.running_processes(), 1);
    d.shutdown().await;
    assert_eq!(d.running_processes(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_suite_passes_when_the_host_synthesises_ready() {
    let d = driver();
    let report = run_suite(&d, &config(json!({"fixture": {"ready": false}}))).await;
    report.assert_ok();
    assert_eq!(report.case("resume"), Some(&Outcome::Passed), "{report}");
    d.shutdown().await;
}
