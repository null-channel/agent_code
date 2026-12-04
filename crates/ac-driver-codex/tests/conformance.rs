//! The ac-driver-api conformance suite and validator against the Codex
//! driver on the fake app-server and the hand-written transcripts. Title
//! requests are on (the default), so every new session also sends its
//! `session_title`, which the validator checks.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
use common::{driver, open_params, open_with, text};

fn config() -> SuiteConfig {
    let mut cfg = SuiteConfig::new(open_params(), text("transcript: plain"));
    cfg.long = Some(text("transcript: long"));
    cfg.permission = Some(text("transcript: permission"));
    cfg.question = Some(text("transcript: question"));
    cfg
}

#[tokio::test]
async fn the_conformance_suite_passes() {
    let (d, world) = driver();
    let report = run_suite(&d, &config()).await;
    report.assert_ok();
    // Every trigger and capability is present: nothing is skipped.
    assert!(
        report.cases.iter().all(|c| c.outcome == Outcome::Passed),
        "{report}"
    );
    // Every app-server the suite started was stopped.
    let launches = world.launches.load(std::sync::atomic::Ordering::SeqCst);
    let kills = world.kills.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(launches, kills);
}

#[tokio::test]
async fn every_transcript_validates() {
    for name in [
        "plain",
        "permission",
        "question",
        "tools",
        "unknown",
        "failed",
        "named",
    ] {
        let (d, _world) = driver();
        let mut s = open_with(&d, open_params()).await;
        s.validator.start_turn_called();
        s.s()
            .start_turn(text(&format!("transcript: {name}")))
            .await
            .unwrap();
        loop {
            match s.next().await {
                ac_protocol::driver::DriverEvent::TurnCompleted(_) => break,
                ac_protocol::driver::DriverEvent::RequestOpened(r) => {
                    let id = r.request.id.clone();
                    s.resolve(
                        &id,
                        ac_protocol::model::Resolution::Declined(Default::default()),
                    )
                    .await;
                }
                _ => {}
            }
        }
        let violations = s.finish().await;
        assert!(violations.is_empty(), "{name}: {violations:?}");
    }
}
