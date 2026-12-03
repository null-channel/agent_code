//! The ac-driver-api conformance suite, run through the ACP driver against
//! the fake agent.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
use common::{FakeConfig, FakeConnector, driver, open_params, text};

fn suite() -> SuiteConfig {
    let mut cfg = SuiteConfig::new(open_params("/tmp"), text("hello"));
    cfg.long = Some(text("long"));
    cfg.permission = Some(text("permission"));
    cfg.question = Some(text("question"));
    cfg.timeout = Duration::from_secs(5);
    cfg
}

#[tokio::test]
async fn a_full_agent_passes() {
    let c = FakeConnector::new(FakeConfig::full());
    let report = run_suite(&driver(&c), &suite()).await;
    report.assert_ok();
    for case in [
        "open",
        "turns",
        "interrupt",
        "permission",
        "question",
        "resume",
        "set_config",
        "images",
    ] {
        assert_eq!(
            report.case(case),
            Some(&Outcome::Passed),
            "{case}:\n{report}"
        );
    }
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}

#[tokio::test]
async fn a_minimal_agent_passes() {
    let c = FakeConnector::new(FakeConfig::minimal());
    let report = run_suite(&driver(&c), &suite()).await;
    report.assert_ok();
    assert!(
        matches!(report.case("resume"), Some(Outcome::Skipped(_))),
        "{report}"
    );
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}

#[tokio::test]
async fn an_agent_with_only_session_load_passes() {
    let mut config = FakeConfig::full();
    config.init["agentCapabilities"]["sessionCapabilities"] = serde_json::json!({});
    config.session = serde_json::json!({
        "modes": {"currentModeId": "default", "availableModes": [
            {"id": "default", "name": "Default"}, {"id": "acceptEdits", "name": "Accept edits"}]}
    });
    let c = FakeConnector::new(config);
    let report = run_suite(&driver(&c), &suite()).await;
    report.assert_ok();
    assert_eq!(report.case("resume"), Some(&Outcome::Passed), "{report}");
    assert!(!c.received("session/load").is_empty());
    assert!(!c.received("session/set_mode").is_empty());
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}
