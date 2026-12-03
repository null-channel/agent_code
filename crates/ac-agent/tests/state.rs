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

/// The session's log file in the state directory.
fn log_path(bed: &Bed) -> std::path::PathBuf {
    let dir = bed.state.path().join("sessions");
    let mut logs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    logs.pop().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_file_only_grows_by_appended_lines() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.turn("one").await;
    let path = log_path(&bed);
    let before = std::fs::read(&path).unwrap();
    s.turn("two").await;
    let after = std::fs::read(&path).unwrap();
    // The old content is untouched; the turn added a turn mark, the prompt
    // and the reply, one line each.
    assert_eq!(&after[..before.len()], &before[..]);
    let added = String::from_utf8(after[before.len()..].to_vec()).unwrap();
    let kinds: Vec<String> = added
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["kind"].to_string())
        .collect();
    assert_eq!(kinds, [r#""turn""#, r#""message""#, r#""message""#]);
    let token = s.token.clone().unwrap();
    s.finish().await;

    // A crash in the middle of a write leaves a cut-off last line; the
    // session still resumes, with everything before it.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut f, br#"{"kind":"message","message":{"role":"us"#).unwrap();
    drop(f);
    let mut params = bed.params(json!({}));
    params.resume = Some(token);
    let mut s = bed.open_with(params).await;
    s.turn("three").await;
    let last = provider.requests().pop().unwrap();
    assert_eq!(last.messages.len(), 5);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_cannot_be_opened_twice_at_once() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.turn("one").await;
    let token = s.token.clone().unwrap();
    let mut params = bed.params(json!({}));
    params.resume = Some(token);

    let Err(err) = S::try_open(&bed.driver, params.clone()).await else {
        panic!("opened twice");
    };
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::InvalidState
    );
    assert!(err.to_string().contains("already open"), "{err}");
    // Another driver on the same state directory (a second server) is
    // refused too.
    let other = Bed::driver(&provider, bed.state.path(), Vec::new());
    let Err(err) = S::try_open(&other, params.clone()).await else {
        panic!("opened twice");
    };
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::InvalidState
    );

    // Once the first is closed, it opens.
    s.finish().await;
    let mut again = S::open(&bed.driver, params.clone()).await;
    again.turn("two").await;
    // Dropping a session without closing it also releases it.
    drop(again.session.take());
    let again = S::open(&bed.driver, params).await;
    again.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forking_at_a_rewound_turn_is_invalid_state() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.turn("ONE").await;
    let two = turn_id(&s.turn("TWO").await);
    s.session().rewind(&two).await.unwrap();
    let err = s.session().fork(Some(&two)).await.unwrap_err();
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::InvalidState
    );
    let err = s.session().fork(Some("never-was")).await.unwrap_err();
    assert_eq!(err.code(), ac_protocol::driver::DriverErrorCode::NotFound);
    // Rewinding to it again is still not found, as the contract says.
    let err = s.session().rewind(&two).await.unwrap_err();
    assert_eq!(err.code(), ac_protocol::driver::DriverErrorCode::NotFound);
    // The rewound turn is remembered across a resume.
    let token = s.token.clone().unwrap();
    s.finish().await;
    let mut params = bed.params(json!({}));
    params.resume = Some(token);
    let mut s = bed.open_with(params).await;
    let err = s.session().fork(Some(&two)).await.unwrap_err();
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::InvalidState
    );
    s.finish().await;
}
