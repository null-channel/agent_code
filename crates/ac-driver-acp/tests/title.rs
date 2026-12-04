//! The agent's `session_info_update` title becomes one `session_title`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_driver_api::NullHost;
use ac_protocol::driver::{DriverEvent, ResumeToken, SessionTitleEvent};
use common::{FakeConfig, FakeConnector, Session, messages, open, open_params, open_with};

fn titles(s: &Session) -> Vec<SessionTitleEvent> {
    s.events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::SessionTitle(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_first_title_is_passed_on_once_without_usage() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    let events = s.turn("title  Fix the parser  ").await;
    assert_eq!(messages(&events), vec!["named"]);
    // The agent repeats its title, then changes it: neither is sent.
    s.turn("title Fix the parser").await;
    s.turn("title Something else").await;
    assert_eq!(
        titles(&s),
        vec![SessionTitleEvent {
            title: "Fix the parser".into(),
            usage: None,
        }]
    );
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:?}");
}

#[tokio::test]
async fn an_empty_or_cleared_title_is_not_sent_and_does_not_use_up_the_title() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;
    s.turn("title").await;
    s.turn("title    ").await;
    let events = s.turn("untitle").await;
    assert_eq!(messages(&events), vec!["unnamed"]);
    assert!(titles(&s).is_empty());
    // A real title later is still passed on.
    s.turn("title At last").await;
    assert_eq!(titles(&s).len(), 1);
    assert_eq!(titles(&s)[0].title, "At last");
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:?}");
}

#[tokio::test]
async fn a_resumed_session_is_not_named() {
    let mut params = open_params("/tmp");
    params.resume = Some(ResumeToken(r#"{"session_id":"s1"}"#.into()));
    // Resumed with `session/resume`, and loaded with `session/load`.
    for resume in [true, false] {
        let mut config = FakeConfig::full();
        if !resume {
            config.init["agentCapabilities"]["sessionCapabilities"] = serde_json::json!({});
        }
        let c = FakeConnector::new(config);
        let mut s = open_with(&c, params.clone(), Arc::new(NullHost)).await;
        let events = s.turn("title Old session").await;
        assert_eq!(messages(&events), vec!["named"]);
        assert!(titles(&s).is_empty(), "resume: {resume}");
        let violations = s.finish().await;
        assert!(violations.is_empty(), "{violations:?}");
    }
}

#[tokio::test]
async fn a_session_opened_with_a_title_is_not_named() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut params = open_params("/tmp");
    params.title = Some("Mine".into());
    let mut s = open_with(&c, params, Arc::new(NullHost)).await;
    let events = s.turn("title The agent's").await;
    assert_eq!(messages(&events), vec!["named"]);
    assert!(titles(&s).is_empty());
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:?}");
}
