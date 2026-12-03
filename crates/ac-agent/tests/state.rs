//! Session state: resume from the state directory, fork, rewind and
//! compaction.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_llm::{ContentBlock, ModelRequest};
use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{ItemBody, NoticeCode};
use common::*;
use serde_json::json;

fn turn_id(events: &[DriverEvent]) -> String {
    events
        .iter()
        .find_map(|e| match e {
            DriverEvent::TurnStarted(t) => Some(t.turn_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// All user text in a request.
fn all_user_text(req: &ModelRequest) -> String {
    req.messages
        .iter()
        .filter(|m| m.role == ac_llm::Role::User)
        .flat_map(|m| m.content.iter())
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_from_the_state_directory_in_a_new_driver() {
    let provider = FakeProvider::new(|req| {
        text(&format!(
            "reply to {}",
            last_user_text(req).lines().last().unwrap_or_default()
        ))
    });
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.turn("remember 42").await;
    let token = s.token.clone().unwrap();
    s.finish().await;

    let driver = Bed::driver(&provider, bed.state.path(), Vec::new());
    let mut params = bed.params(json!({}));
    params.resume = Some(token);
    let mut s = S::open(&driver, params).await;
    s.turn("what was it?").await;
    let last = provider.requests().pop().unwrap();
    assert_eq!(last.messages.len(), 3);
    assert!(all_user_text(&last).contains("remember 42"));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn fork_and_rewind_cut_the_conversation() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    let one = turn_id(&s.turn("ONE").await);
    let two = turn_id(&s.turn("TWO").await);

    let token = s.session().fork(Some(&one)).await.unwrap();
    let mut params = bed.params(json!({}));
    params.resume = Some(token);
    let mut f = S::open(&bed.driver, params).await;
    f.turn("THREE").await;
    let req = provider.requests().pop().unwrap();
    let text = all_user_text(&req);
    assert!(text.contains("ONE") && !text.contains("TWO") && text.contains("THREE"));
    f.finish().await;

    s.session().rewind(&two).await.unwrap();
    s.turn("FOUR").await;
    let text = all_user_text(&provider.requests().pop().unwrap());
    assert!(text.contains("ONE") && !text.contains("TWO") && text.contains("FOUR"));
    let err = s.session().rewind(&two).await.unwrap_err();
    assert_eq!(err.code(), ac_protocol::driver::DriverErrorCode::NotFound);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn compacts_when_over_the_budget() {
    let provider = FakeProvider::new(|req| {
        if last_user_text(req).contains("Write that summary now") {
            text("SUMMARY: the person sent a long text")
        } else {
            text("noted")
        }
    });
    let bed = Bed::new(provider.clone());
    let settings = json!({"limits": {"context_tokens": 400, "keep_recent_turns": 1}});
    let mut s = bed.open(settings).await;
    let first = turn_id(&s.turn(&"long text ".repeat(200)).await);
    let events = s.turn("short").await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, DriverEvent::ItemCompleted(i)
        if matches!(&i.item.body, ItemBody::Notice(n) if n.code == NoticeCode::Compaction)))
    );
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 3, "turn one, the summary, turn two");
    let summary_req = &reqs[1];
    // The summary request extends the old history (append only).
    assert_eq!(summary_req.messages[..1], reqs[0].messages[..]);
    assert_eq!(summary_req.messages.len(), 3);
    let main = &reqs[2];
    assert_eq!(main.messages.len(), 2);
    assert!(last_user_text(main).contains("short"));
    assert!(all_user_text(main).contains("SUMMARY: the person sent a long text"));
    assert!(!all_user_text(main).contains("long text long text"));
    // The summary request's usage counts toward the turn.
    let u = completed_turn(&events).usage.clone().unwrap();
    assert_eq!(u.tokens.unwrap().input, Some(200));

    // The old history was kept: rewinding to turn one restores it.
    s.session().rewind(&first).await.unwrap();
    s.turn("again").await;
    let last = provider.requests().pop().unwrap();
    assert_eq!(last.messages.len(), 1);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stops_calling_the_model_when_the_server_drops_the_events() {
    let provider = FakeProvider::new(|_| call("c", "glob", json!({"pattern": "*.txt"})));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    s.start("loop forever").await;
    // The server goes away: its end of the event channel is dropped.
    drop(std::mem::replace(
        &mut s.rx,
        tokio::sync::mpsc::channel(1).1,
    ));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let n = provider.requests().len();
    assert!(n < 5, "the loop went on unseen for {n} model requests");
    let session = s.session.take().unwrap();
    session.close().await.unwrap();
}
