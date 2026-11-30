//! The mock driver passes the full conformance suite, with every capability
//! and with each optional one turned off.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::MockDriver;
use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
use common::{open_params, text};
use serde_json::{Value, json};

fn config(settings: Value) -> SuiteConfig {
    let mut cfg = SuiteConfig::new(open_params(settings), text("hello"));
    cfg.long = Some(text("script: interrupt"));
    cfg.permission = Some(text("script: permission"));
    cfg.question = Some(text("script: question"));
    cfg
}

#[tokio::test(start_paused = true)]
async fn mock_with_every_capability_passes() {
    let report = run_suite(&MockDriver::new(), &config(json!({}))).await;
    report.assert_ok();
    // Nothing skipped with every trigger and capability present.
    assert!(
        report.cases.iter().all(|c| c.outcome == Outcome::Passed),
        "{report}"
    );
}

#[tokio::test(start_paused = true)]
async fn mock_without_optional_capabilities_passes() {
    let settings = [
        json!({"capabilities": {"steer": false}}),
        json!({"capabilities": {"fork": false}}),
        json!({"capabilities": {"rewind": "none"}}),
        json!({"capabilities": {"resume": false}}),
        json!({"capabilities": {"images": false}}),
        json!({"capabilities": {"questions": false}}),
        json!({"capabilities": {"permission_modes": ["ask"], "config": []}}),
        json!({"capabilities": {"usage": "context_only", "cost": "none", "reasoning": "none"}}),
        json!({"capabilities": {
            "resume": false, "steer": false, "fork": false, "rewind": "none",
            "images": false, "questions": false, "plan": false, "subagents": false,
            "usage": "none", "cost": "none", "rate_limits": false
        }}),
    ];
    for s in settings {
        let report = run_suite(&MockDriver::new(), &config(s.clone())).await;
        assert!(report.is_ok(), "settings {s}:\n{report}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_suite_runs_with_only_a_plain_trigger() {
    let cfg = SuiteConfig::new(open_params(json!({})), text("hello"));
    let report = run_suite(&MockDriver::new(), &cfg).await;
    report.assert_ok();
    assert!(matches!(
        report.case("interrupt"),
        Some(Outcome::Skipped(_))
    ));
    assert_eq!(report.case("turns"), Some(&Outcome::Passed));
}
