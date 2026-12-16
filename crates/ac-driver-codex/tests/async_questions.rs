//! Async questions arrive as messages, not JSON-RPC server requests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::driver::{DriverError, DriverEvent};
use ac_protocol::model::{ItemBody, RequestBody, Resolution};
use common::{driver, open_with, params_with, text};
use serde_json::{Value, json};

fn answers(answers: Value) -> Resolution {
    serde_json::from_value(json!({"type":"answers", "answers": answers})).unwrap()
}

#[tokio::test]
async fn messages_open_once_and_answers_steer_the_running_turn() {
    let (d, world) = driver();
    let mut s = open_with(&d, params_with(json!({"titles":false}))).await;
    s.validator.start_turn_called();
    s.s()
        .start_turn(text("transcript: async-questions"))
        .await
        .unwrap();
    let events = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await;
    let Some(DriverEvent::RequestOpened(first)) = events.last() else {
        panic!()
    };
    let request = &first.request;
    assert_eq!(request.item_id.as_deref(), Some("ask"));
    assert_eq!(request.liveness.as_str(), "live_async");
    let RequestBody::Question(q) = &request.body else {
        panic!()
    };
    let qs = &q.question.questions;
    assert_eq!(qs.len(), 2);
    assert_eq!(qs[0].options.as_ref().unwrap()[1].label, "release");
    assert!(qs[0].allow_other && qs[1].options.is_none());
    let more = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await;
    assert!(
        more.iter()
            .any(|e| matches!(e, DriverEvent::ItemCompleted(i) if matches!(
        &i.item.body, ItemBody::AgentMessage(m) if m.text == "Continuing work.")))
    );
    let Some(DriverEvent::RequestOpened(second)) = more.last() else {
        panic!()
    };
    assert_eq!(second.request.item_id.as_deref(), Some("ask2"));

    let bad = answers(json!({"0":{"option_ids":["99"]}}));
    assert!(matches!(
        s.s().resolve_request(&request.id, bad).await,
        Err(DriverError::InvalidParams { .. })
    ));
    s.resolve(&second.request.id, Resolution::Declined(Default::default()))
        .await;
    assert!(world.calls("turn/steer").is_empty());
    let reply =
        answers(json!({"0":{"option_ids":["1"]},"1":{"option_ids":[],"text":"Line 1\nLine 2"}}));
    s.resolve(&request.id, reply.clone()).await;
    assert!(matches!(
        s.s().resolve_request(&request.id, reply).await,
        Err(DriverError::NotFound { .. })
    ));
    let calls = world.calls("turn/steer");
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0]["threadId"],
        world.calls("turn/start")[0]["threadId"]
    );
    let turn = events
        .iter()
        .find_map(|e| match e {
            DriverEvent::TurnStarted(t) => Some(&t.turn_id),
            _ => None,
        })
        .unwrap();
    assert_eq!(calls[0]["expectedTurnId"], *turn);
    let value = calls[0]["input"][0]["text"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1;
    assert_eq!(
        serde_json::from_str::<Value>(value).unwrap(),
        json!([
            {"question":"Which branch?", "answer":"release"},
            {"question":"Notes?", "answer":"Line 1\nLine 2"}
        ])
    );
    assert!(world.calls("<response>").is_empty());
    s.s().interrupt().await.unwrap();
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert!(s.finish().await.is_empty());
}

#[tokio::test]
async fn unanswered_questions_expire_and_cannot_steer_a_later_turn() {
    let (d, world) = driver();
    let mut s = open_with(&d, params_with(json!({"titles":false}))).await;
    for _ in 0..2 {
        s.validator.start_turn_called();
        s.s()
            .start_turn(text("transcript: async-questions"))
            .await
            .unwrap();
        s.until(|e| matches!(e, DriverEvent::RequestOpened(_)))
            .await;
        s.until(|e| matches!(e, DriverEvent::RequestOpened(_)))
            .await;
        if let Some(id) = s.events.iter().find_map(|e| match e {
            DriverEvent::RequestWithdrawn(w) => Some(w.request_id.clone()),
            _ => None,
        }) {
            let reply = answers(json!({"0":{"option_ids":["0"]}}));
            assert!(matches!(
                s.s().resolve_request(&id, reply).await,
                Err(DriverError::NotFound { .. })
            ));
        }
        s.s().interrupt().await.unwrap();
        let end = s
            .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
            .await;
        assert_eq!(
            end.iter()
                .filter(|e| matches!(e, DriverEvent::RequestWithdrawn(_)))
                .count(),
            2
        );
    }
    assert!(world.calls("turn/steer").is_empty());
    assert!(s.finish().await.is_empty());
}
