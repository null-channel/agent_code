//! The native agent names a new session: one title request beside the first
//! turn, its usage kept apart from the turn's, and nothing when the session
//! is resumed, opened with a title, or `titles = false`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ac_llm::{LlmError, ModelRequest, ModelStream, StopReason};
use ac_protocol::driver::{DriverEvent, SessionTitleEvent};
use ac_protocol::model::Usage;
use common::{
    Bed, FakeProvider, MODEL, Reply, S, completed_turn, is_title_request, reply, text, usage,
};
use serde_json::json;

const SYSTEM: &str = "Write a short title, at most six words, for a coding session that \
starts with the message below. Answer with the title only: no quotes, no final full stop.";

/// Title requests get `title`; every other request "hi" with 100/10 tokens.
fn router(title: impl Fn() -> Reply + Send + 'static) -> Arc<FakeProvider> {
    FakeProvider::new(move |req: &ModelRequest| {
        if is_title_request(req) {
            title()
        } else {
            text("hi")
        }
    })
}

fn titled(t: &str) -> Reply {
    reply(Some(t), vec![], StopReason::EndTurn, usage(30, 5))
}

fn title_requests(p: &FakeProvider) -> Vec<ModelRequest> {
    p.requests().into_iter().filter(is_title_request).collect()
}

fn titles(s: &S) -> Vec<SessionTitleEvent> {
    s.events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::SessionTitle(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Waits for the session's title, which may come after the turn ends.
async fn wait_title(s: &mut S) -> SessionTitleEvent {
    if let Some(t) = titles(s).pop() {
        return t;
    }
    match s
        .wait_for(|e| matches!(e, DriverEvent::SessionTitle(_)))
        .await
    {
        DriverEvent::SessionTitle(t) => t,
        _ => unreachable!(),
    }
}

/// The turn's own usage: the turn's requests only.
fn assert_turn_usage(u: &Usage) {
    let tokens = u.tokens.unwrap();
    assert_eq!((tokens.input, tokens.output), (Some(100), Some(10)));
    assert_eq!(u.models.len(), 1);
    assert_eq!(u.models[0].model, MODEL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_is_named_once_with_the_requests_own_usage() {
    let provider = router(|| titled("  Fix the parser  "));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"titles": true})).await;
    let events = s.turn("Please fix the parser").await;
    assert_turn_usage(completed_turn(&events).usage.as_ref().unwrap());
    let t = wait_title(&mut s).await;
    assert_eq!(t.title, "Fix the parser");
    let u = t.usage.unwrap();
    let tokens = u.tokens.unwrap();
    assert_eq!((tokens.input, tokens.output), (Some(30), Some(5)));
    assert_eq!(u.models.len(), 1);
    assert_eq!(u.models[0].model, MODEL);
    assert_eq!(u.models[0].tokens, Some(tokens));
    assert!(u.context.is_none() && u.tool_calls.is_none());

    // The request: the system text verbatim, the typed text alone (no
    // environment note), no tools, no effort, a small output limit.
    let reqs = title_requests(&provider);
    assert_eq!(reqs.len(), 1);
    let req = &reqs[0];
    assert_eq!(req.system.as_deref(), Some(SYSTEM));
    assert_eq!(req.model, "claude-opus-5-5");
    assert!(req.tools.is_empty());
    assert_eq!(req.effort, None);
    assert_eq!(req.max_output_tokens, Some(400));
    assert_eq!(req.messages.len(), 1);
    assert_eq!(common::last_user_text(req), "Please fix the parser");

    // Later turns ask for nothing and their usage is their own.
    let events = s.turn("And the tests").await;
    assert_turn_usage(completed_turn(&events).usage.as_ref().unwrap());
    assert_eq!(title_requests(&provider).len(), 1);
    let events = s.finish().await;
    let n = events
        .iter()
        .filter(|e| matches!(e, DriverEvent::SessionTitle(_)))
        .count();
    assert_eq!(n, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn title_model_names_the_model() {
    let provider = router(|| titled("Small title"));
    let bed = Bed::new(provider.clone());
    let mut s = bed
        .open(json!({"titles": true, "title_model": "fake/small"}))
        .await;
    let events = s.turn("hello").await;
    assert_turn_usage(completed_turn(&events).usage.as_ref().unwrap());
    let t = wait_title(&mut s).await;
    assert_eq!(t.usage.unwrap().models[0].model, "fake/small");
    assert_eq!(title_requests(&provider)[0].model, "small");
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_title_when_resumed_opened_with_one_or_turned_off() {
    let provider = router(|| titled("Never"));
    let bed = Bed::new(provider.clone());

    // `titles = false` (the harness's default, said here outright).
    let mut s = bed.open(json!({"titles": false})).await;
    s.turn("first").await;
    let token = s.token.clone().unwrap();
    s.finish().await;

    // Resumed.
    let mut params = bed.params(json!({"titles": true}));
    params.resume = Some(token);
    let mut s = bed.open_with(params).await;
    s.turn("again").await;
    s.finish().await;

    // Opened with a title.
    let mut params = bed.params(json!({"titles": true}));
    params.title = Some("Mine".into());
    let mut s = bed.open_with(params).await;
    s.turn("named by a person").await;
    // Give a title request time to show, were one made.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let events = s.finish().await;

    assert!(title_requests(&provider).is_empty());
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::SessionTitle(_)))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_or_empty_title_leaves_the_turn_untouched() {
    let failures: Vec<fn() -> Reply> = vec![
        || Reply::Fail(LlmError::Authentication("no".into())),
        || titled("   "),
        || {
            reply(
                Some("No"),
                vec![],
                StopReason::Refusal {
                    category: None,
                    explanation: None,
                },
                usage(1, 1),
            )
        },
    ];
    for failure in failures {
        let provider = router(failure);
        let bed = Bed::new(provider.clone());
        let mut s = bed.open(json!({"titles": true})).await;
        let events = s.turn("hello").await;
        let done = completed_turn(&events);
        assert_eq!(done.stop_reason, ac_protocol::model::StopReason::EndTurn);
        assert!(done.error.is_none());
        assert_turn_usage(done.usage.as_ref().unwrap());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(title_requests(&provider).len(), 1);
        let events = s.finish().await;
        // No title, notice or error came of it.
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, DriverEvent::SessionTitle(_) | DriverEvent::Fatal(_)))
        );
        assert!(!events.iter().any(|e| matches!(
            e,
            DriverEvent::ItemCompleted(i)
                if matches!(i.item.body, ac_protocol::model::ItemBody::Notice(_))
        )));
    }
}

/// A title answer that never ends; `dropped` is set when the request is
/// abandoned.
fn hanging(dropped: Arc<AtomicBool>) -> Reply {
    struct Guard(Arc<AtomicBool>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let guard = Guard(dropped);
    let stream = futures::stream::poll_fn(
        move |_| -> std::task::Poll<Option<Result<ac_llm::StreamEvent, LlmError>>> {
            let _keep = &guard;
            std::task::Poll::Pending
        },
    );
    Reply::Stream(ModelStream::new(stream))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_title_does_not_hold_the_turn_and_closing_stops_it() {
    let dropped = Arc::new(AtomicBool::new(false));
    let flag = dropped.clone();
    let provider = router(move || hanging(flag.clone()));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"titles": true})).await;
    let events = s.turn("hello").await;
    assert_turn_usage(completed_turn(&events).usage.as_ref().unwrap());
    s.turn("more").await;
    assert_eq!(title_requests(&provider).len(), 1);
    assert!(!dropped.load(Ordering::SeqCst));
    let events = s.finish().await;
    assert!(
        dropped.load(Ordering::SeqCst),
        "the title request outlived the session"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::SessionTitle(_)))
    );
}

#[tokio::test(start_paused = true)]
async fn a_title_request_gives_up_after_its_time_limit() {
    let dropped = Arc::new(AtomicBool::new(false));
    let flag = dropped.clone();
    let provider = router(move || hanging(flag.clone()));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"titles": true})).await;
    s.turn("hello").await;
    assert!(!dropped.load(Ordering::SeqCst));
    tokio::time::sleep(Duration::from_secs(25)).await;
    assert!(dropped.load(Ordering::SeqCst), "still waiting after 25 s");
    let events = s.finish().await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::SessionTitle(_)))
    );
}
