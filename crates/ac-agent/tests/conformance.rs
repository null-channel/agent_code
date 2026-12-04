//! The ac-driver-api conformance suite against the native driver on the
//! fake provider.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
use ac_llm::ModelRequest;
use ac_protocol::model::ContentBlock;
use common::{
    Bed, FakeProvider, Reply, call, ends_with_results, is_title_request, last_user_text, text,
};
use serde_json::json;

fn router(req: &ModelRequest) -> Reply {
    if is_title_request(req) {
        return text("Saying hi");
    }
    if ends_with_results(req) {
        return text("done");
    }
    let t = last_user_text(req);
    if t.contains("LONG") {
        Reply::Hang
    } else if t.contains("PERMISSION") {
        call("c1", "bash", json!({"command": "true"}))
    } else if t.contains("QUESTION") {
        call(
            "q1",
            "question",
            json!({"questions": [{"question": "Which one?", "options": [{"label": "A"}, {"label": "B"}]}]}),
        )
    } else {
        text("hi")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn passes_the_conformance_suite() {
    let bed = Bed::new(FakeProvider::new(router));
    // With titles on: each new session the suite opens is named beside its
    // first turn.
    let params = bed.params(json!({"titles": true}));
    let mut cfg = SuiteConfig::new(params, vec![ContentBlock::text("say hi")]);
    cfg.long = Some(vec![ContentBlock::text("LONG task")]);
    cfg.permission = Some(vec![ContentBlock::text("PERMISSION please")]);
    cfg.question = Some(vec![ContentBlock::text("QUESTION me")]);
    let report = run_suite(&bed.driver, &cfg).await;
    report.assert_ok();
    // The suite's new sessions asked for titles.
    assert!(bed.provider.requests().iter().any(is_title_request));
    // Every case applies to this driver: nothing is skipped.
    for c in &report.cases {
        assert!(
            !matches!(c.outcome, Outcome::Skipped(_)),
            "case {} was skipped:\n{report}",
            c.name
        );
    }
}
