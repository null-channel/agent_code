//! Fork, rewind, resume and steer on the mock do something observable and
//! deterministic.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_driver_api::MockDriver;
use ac_protocol::driver::{DriverError, DriverEvent};
use ac_protocol::model::{ContentBlock, ImageBlock};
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

fn token(s: &Session) -> ac_protocol::driver::ResumeToken {
    match &s.events[0] {
        DriverEvent::Ready(r) => r.resume_token.clone().unwrap(),
        _ => panic!("no ready"),
    }
}

#[tokio::test(start_paused = true)]
async fn rewind_removes_turns_from_the_history() {
    let mut s = open_default().await;
    s.turn("one").await;
    let two = turn_id(&s.turn("two").await);
    s.turn("three").await;
    s.s().rewind(&two).await.unwrap();
    let events = s.turn("script: history").await;
    assert_eq!(
        messages(&events),
        vec!["Conversation so far:\n1. one".to_owned()]
    );
    let r = s.s().rewind(&two).await;
    assert!(matches!(r, Err(DriverError::NotFound { .. })));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn fork_copies_the_history_up_to_a_turn() {
    let driver = MockDriver::new();
    let mut s = open_with(&driver, open_params(json!({}))).await;
    let one = turn_id(&s.turn("one").await);
    s.turn("two").await;
    let fork = s.s().fork(Some(&one)).await.unwrap();
    s.assert_valid().await;

    let mut params = open_params(json!({}));
    params.resume = Some(fork);
    let mut f = open_with(&driver, params).await;
    let events = f.turn("script: history").await;
    assert_eq!(
        messages(&events),
        vec!["Conversation so far:\n1. one".to_owned()]
    );
    f.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn resume_restores_the_conversation() {
    let driver = MockDriver::new();
    let mut s = open_with(&driver, open_params(json!({}))).await;
    let first_turn = turn_id(&s.turn("one").await);
    let token = token(&s);
    s.assert_valid().await;

    // Same driver instance: the store has every turn.
    let mut params = open_params(json!({}));
    params.resume = Some(token.clone());
    let mut r = open_with(&driver, params.clone()).await;
    let events = r.turn("script: history").await;
    assert_eq!(
        messages(&events),
        vec!["Conversation so far:\n1. one".to_owned()]
    );
    assert_ne!(turn_id(&events), first_turn, "turn ids stay unique");
    r.assert_valid().await;

    // A fresh driver (a restart) falls back to the token's own history.
    let mut r = open_with(&MockDriver::new(), params).await;
    let events = r.turn("script: history").await;
    assert_eq!(
        messages(&events),
        vec!["Conversation so far:\n(no earlier turns)".to_owned()]
    );
    r.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn resume_needs_the_capability() {
    use ac_driver_api::{Driver, NullHost};
    let mut s = open_default().await;
    let token = token(&s);
    s.close().await;
    let mut params = open_params(json!({"capabilities": {"resume": false}}));
    params.resume = Some(token);
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let r = MockDriver::new()
        .open(params, std::sync::Arc::new(NullHost), tx)
        .await;
    assert!(matches!(r, Err(DriverError::Unsupported { capability }) if capability == "resume"));
}

#[tokio::test(start_paused = true)]
async fn steer_is_acknowledged_in_the_running_turn() {
    let mut s = open_default().await;
    s.start(text("script: interrupt")).await;
    s.until(|e| matches!(e, DriverEvent::ItemDelta(_))).await;
    s.s().steer(text("use the other file")).await.unwrap();
    let ack = s
        .until(|e| matches!(e, DriverEvent::ItemCompleted(_)))
        .await;
    assert_eq!(
        messages(&[ack]),
        vec!["Steered: use the other file".to_owned()]
    );
    s.s().interrupt().await.unwrap();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    let r = s.s().steer(text("late")).await;
    assert!(matches!(r, Err(DriverError::InvalidState { .. })));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn optional_methods_name_their_capability_when_off() {
    let mut s =
        open(json!({"capabilities": {"steer": false, "fork": false, "rewind": "none"}})).await;
    let steer = s.s().steer(text("x")).await;
    assert!(matches!(steer, Err(DriverError::Unsupported { capability }) if capability == "steer"));
    let fork = s.s().fork(None).await;
    assert!(matches!(fork, Err(DriverError::Unsupported { capability }) if capability == "fork"));
    let rewind = s.s().rewind("t").await;
    assert!(
        matches!(rewind, Err(DriverError::Unsupported { capability }) if capability == "rewind")
    );
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn images_are_counted_or_refused() {
    let image = ContentBlock::Image(ImageBlock {
        media_type: "image/png".into(),
        data: Some("AAAA".into()),
        size: None,
    });
    let mut s = open_default().await;
    s.start(vec![ContentBlock::text("look"), image.clone()])
        .await;
    let from = s.events.len();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(
        messages(&s.events[from..]),
        vec!["You said: look [1 image(s)]".to_owned()]
    );
    s.assert_valid().await;

    let mut s = open(json!({"capabilities": {"images": false}})).await;
    let r = s.s().start_turn(vec![image]).await;
    assert!(matches!(r, Err(DriverError::Unsupported { capability }) if capability == "images"));
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn start_turn_while_running_is_invalid_state() {
    let mut s = open_default().await;
    s.start(text("script: interrupt")).await;
    let r = s.s().start_turn(text("again")).await;
    assert!(matches!(r, Err(DriverError::InvalidState { .. })));
    s.s().interrupt().await.unwrap();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    // Interrupting with nothing running is fine.
    s.s().interrupt().await.unwrap();
    s.assert_valid().await;
}

#[tokio::test(start_paused = true)]
async fn close_mid_turn_ends_the_turn_first() {
    let mut s = open_default().await;
    s.start(text("script: interrupt")).await;
    s.close().await;
    assert!(matches!(
        s.events.last(),
        Some(DriverEvent::TurnCompleted(_))
    ));
    s.assert_valid().await;
}
