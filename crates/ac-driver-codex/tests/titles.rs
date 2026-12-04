//! Naming a session on the fake app-server: the title request in its own
//! thread, Codex's own thread name, and when neither may happen.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use ac_driver_codex::title::TITLE_INSTRUCTIONS;
use ac_driver_codex::{CodexDriver, TitlePrices};
use ac_protocol::driver::{DriverEvent, SessionTitleEvent};
use ac_protocol::model::{Billing, ItemBody, StopReason, TokenUsage, Usage};
use common::{
    Session, World, driver, driver_with_prices, open_params, open_with, params_with, text,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

/// Polls `cond` for up to five seconds.
async fn eventually(what: &str, cond: impl Fn() -> bool) {
    for _ in 0..500 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Waits until the driver has no title request running, then takes every
/// event already sent.
async fn settle(d: &CodexDriver, s: &mut Session) -> Vec<DriverEvent> {
    eventually("the title request to end", || {
        d.running_title_requests() == 0
    })
    .await;
    let mut out = Vec::new();
    while let Ok(e) = s.rx.try_recv() {
        s.validator.event(&e);
        s.events.push(e.clone());
        out.push(e);
    }
    out
}

fn titles(events: &[DriverEvent]) -> Vec<SessionTitleEvent> {
    events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::SessionTitle(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Runs a turn and waits for the session's title as well.
async fn turn_and_title(s: &mut Session, prompt: &str) -> (Vec<DriverEvent>, SessionTitleEvent) {
    let mut events = s.turn(text(prompt)).await;
    if titles(&events).is_empty() {
        events.extend(s.until(|e| matches!(e, DriverEvent::SessionTitle(_))).await);
    }
    let t = titles(&events);
    assert_eq!(t.len(), 1, "{events:?}");
    (events, t[0].clone())
}

fn turn_usage(events: &[DriverEvent]) -> Option<Usage> {
    events.iter().find_map(|e| match e {
        DriverEvent::TurnCompleted(t) => Some(t.usage.clone()),
        _ => None,
    })?
}

fn turn_stop(events: &[DriverEvent]) -> StopReason {
    events
        .iter()
        .find_map(|e| match e {
            DriverEvent::TurnCompleted(t) => Some(t.stop_reason.clone()),
            _ => None,
        })
        .unwrap()
}

/// The plain transcript's usage: 1000 input of which 200 cached, 50 output
/// of which 10 reasoning.
fn plain_tokens() -> TokenUsage {
    TokenUsage {
        input: Some(800),
        output: Some(50),
        cache_read: Some(200),
        cache_write: None,
        reasoning: Some(10),
    }
}

fn title_thread_start(world: &World) -> Value {
    let starts = world.title_calls("thread/start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    starts[0].clone()
}

#[tokio::test]
async fn a_new_session_gets_one_title_with_usage() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let (events, title) = turn_and_title(&mut s, "Fix the flaky retry test in ac-store").await;
    assert_eq!(title.title, "Fix the flaky retry test");
    // The title thread's usage, cached input subtracted, billed like the
    // session; its context is not the session's.
    let usage = title.usage.unwrap();
    assert_eq!(
        usage.tokens,
        Some(TokenUsage {
            input: Some(200),
            output: Some(12),
            cache_read: Some(100),
            cache_write: None,
            reasoning: Some(0),
        })
    );
    assert_eq!(usage.billing, Some(Billing::Subscription));
    assert_eq!(usage.context, None);
    // The model that made the title is named, with the same tokens, so the
    // server prices the row under it and not under the session's model.
    assert_eq!(usage.models.len(), 1, "{:?}", usage.models);
    assert!(!usage.models[0].model.is_empty());
    assert_eq!(usage.models[0].tokens, usage.tokens);
    assert_eq!(usage.models[0].cost, None);
    // The turn's own usage is untouched.
    assert_eq!(turn_usage(&events).unwrap().tokens, Some(plain_tokens()));

    // The calls the title request made.
    let start = title_thread_start(&world);
    assert_eq!(start["ephemeral"], json!(true));
    assert_eq!(start["sandbox"], json!("read-only"));
    assert_eq!(start["approvalPolicy"], json!("never"));
    assert_eq!(start["developerInstructions"], json!(TITLE_INSTRUCTIONS));
    assert_eq!(start["cwd"], json!("/w"));
    // No prices: the session's own model, at its lowest effort.
    assert_eq!(start["model"], json!("gpt-5.5-codex"));
    let turn = world.title_calls("turn/start");
    assert_eq!(turn.len(), 1);
    assert_eq!(
        turn[0]["input"],
        json!([{"type": "text", "text": "Fix the flaky retry test in ac-store"}])
    );
    assert_eq!(turn[0]["model"], json!("gpt-5.5-codex"));
    assert_eq!(turn[0]["effort"], json!("low"));
    assert_eq!(turn[0]["approvalPolicy"], json!("never"));
    assert_eq!(turn[0]["sandboxPolicy"], json!({"type": "readOnly"}));
    assert_eq!(turn[0]["outputSchema"]["required"], json!(["title"]));
    assert_eq!(
        turn[0]["outputSchema"]["properties"]["title"]["type"],
        json!("string")
    );
    eventually("the title thread to be unsubscribed", || {
        world.title_calls("thread/unsubscribe").len() == 1
    })
    .await;

    // A second turn asks for nothing more.
    s.turn(text("And the docs")).await;
    settle(&d, &mut s).await;
    assert_eq!(world.title_calls("thread/start").len(), 1);
    assert_eq!(titles(&s.events).len(), 1);
    // The session's own turn started first, and the title thread is not the
    // session's.
    let session_thread = world.calls("thread/start");
    assert_eq!(session_thread.len(), 1);
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn the_title_thread_stays_out_of_the_session() {
    let (d, world) = driver();
    *world.title_script.lock().unwrap() = "title-noisy".into();
    let mut s = open_with(&d, open_params()).await;
    let (mut events, title) = turn_and_title(&mut s, "transcript: plain").await;
    events.extend(settle(&d, &mut s).await);
    assert_eq!(title.title, "Noisy but named");
    let t = title.usage.unwrap().tokens.unwrap();
    assert_eq!(
        (t.input, t.output, t.reasoning),
        (Some(5000), Some(900), Some(400))
    );

    // Only the plain transcript's message reached the session: no
    // reasoning, command, plan, notice, request or second usage.
    for e in &events {
        let item = match e {
            DriverEvent::ItemStarted(i) => Some(&i.item),
            DriverEvent::ItemCompleted(i) => Some(&i.item),
            _ => None,
        };
        if let Some(item) = item {
            assert_eq!(item.id, "msg-1", "{e:?}");
            assert!(matches!(item.body, ItemBody::AgentMessage(_)), "{e:?}");
        }
        match e {
            DriverEvent::ItemDelta(x) => assert_eq!(x.item_id, "msg-1", "{e:?}"),
            DriverEvent::ItemUpdated(_)
            | DriverEvent::RequestOpened(_)
            | DriverEvent::RequestWithdrawn(_)
            | DriverEvent::Fatal(_) => panic!("leaked: {e:?}"),
            DriverEvent::Usage(u) => assert_eq!(u.usage.tokens, Some(plain_tokens())),
            _ => {}
        }
    }
    assert_eq!(turn_usage(&events).unwrap().tokens, Some(plain_tokens()));
    assert_eq!(turn_stop(&events), StopReason::EndTurn);

    // The title thread's requests were declined, not answered as unknown,
    // and never seen by the session (the session answered none).
    let replies: Vec<Value> = world.replies.lock().unwrap().clone();
    assert_eq!(replies.len(), 3, "{replies:?}");
    assert_eq!(replies[0]["result"], json!({"decision": "decline"}));
    assert_eq!(replies[1]["result"], json!({"answers": {}}));
    assert_eq!(replies[2]["error"]["code"], json!(-32601));
    assert!(world.calls("<response>").is_empty());
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn a_session_opened_with_a_title_is_never_named() {
    let (d, world) = driver();
    let mut p = open_params();
    p.title = Some("Mine".into());
    let mut s = open_with(&d, p).await;
    // Codex's own name is not passed on either.
    let mut events = s.turn(text("transcript: named")).await;
    events.extend(settle(&d, &mut s).await);
    assert!(titles(&events).is_empty(), "{events:?}");
    assert!(world.title_calls("thread/start").is_empty());
    assert!(world.title_calls("turn/start").is_empty());
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn a_resumed_session_is_never_named() {
    let (d, world) = driver();
    let first = open_with(&d, params_with(json!({"titles": false}))).await;
    let token = match &first.events[0] {
        DriverEvent::Ready(r) => r.resume_token.clone().unwrap(),
        e => panic!("{e:?}"),
    };
    assert_eq!(first.finish().await, vec![]);
    let mut p = open_params();
    p.resume = Some(token);
    let mut s = open_with(&d, p).await;
    let mut events = s.turn(text("transcript: named")).await;
    events.extend(settle(&d, &mut s).await);
    assert!(titles(&events).is_empty(), "{events:?}");
    assert!(world.title_calls("thread/start").is_empty());
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn titles_false_asks_nothing_but_passes_codex_s_name_on() {
    let (d, world) = driver();
    let mut s = open_with(&d, params_with(json!({"titles": false}))).await;
    let mut events = s.turn(text("transcript: named")).await;
    events.extend(settle(&d, &mut s).await);
    // Another thread's name, an empty name and a second name are ignored.
    let t = titles(&events);
    assert_eq!(t.len(), 1, "{events:?}");
    assert_eq!(t[0].title, "Codex named it");
    assert_eq!(t[0].usage, None);
    assert!(world.title_calls("thread/start").is_empty());
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn codex_s_name_and_the_request_make_one_title() {
    // Both race: whichever is first is the only title.
    let (d, _world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let mut events = s.turn(text("transcript: named")).await;
    events.extend(settle(&d, &mut s).await);
    let t = titles(&events);
    assert_eq!(t.len(), 1, "{events:?}");
    assert!(
        ["Codex named it", "Fix the flaky retry test"].contains(&t[0].title.as_str()),
        "{t:?}"
    );
    assert_eq!(s.finish().await, vec![]);

    // The request first, Codex's name later: dropped.
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let (_, title) = turn_and_title(&mut s, "hello").await;
    assert_eq!(title.title, "Fix the flaky retry test");
    // Every thread, the session's and the title thread, gets a name.
    let threads: Vec<String> = world.threads.lock().unwrap().keys().cloned().collect();
    assert_eq!(threads.len(), 2);
    for t in threads {
        world.inject(json!({"method": "thread/name/updated",
            "params": {"threadId": t, "threadName": "Too late"}}));
    }
    s.turn(text("more")).await;
    let events = settle(&d, &mut s).await;
    assert!(titles(&events).is_empty(), "{events:?}");
    assert_eq!(titles(&s.events).len(), 1);
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn title_model_names_the_model() {
    let (d, world) = driver_with_prices(TitlePrices::new(|_| Some(1.0)));
    let mut s = open_with(&d, params_with(json!({"title_model": "gpt-5.5-mini"}))).await;
    turn_and_title(&mut s, "hello").await;
    assert_eq!(title_thread_start(&world)["model"], json!("gpt-5.5-mini"));
    let turn = &world.title_calls("turn/start")[0];
    assert_eq!(turn["model"], json!("gpt-5.5-mini"));
    assert_eq!(turn["effort"], json!("low"));
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn the_cheapest_listed_model_makes_the_title() {
    let prices = TitlePrices::new(|id| match id {
        "gpt-5.5-codex" => Some(0.01),
        "gpt-5.5-mini" => Some(0.002),
        // Hidden: never chosen.
        "internal-x" => Some(0.0),
        _ => None,
    });
    let (d, world) = driver_with_prices(prices);
    let mut s = open_with(&d, open_params()).await;
    turn_and_title(&mut s, "hello").await;
    assert_eq!(title_thread_start(&world)["model"], json!("gpt-5.5-mini"));
    assert_eq!(world.title_calls("turn/start")[0]["effort"], json!("low"));
    assert_eq!(s.finish().await, vec![]);

    // No listed model has a price: the session's model.
    let (d, world) = driver_with_prices(TitlePrices::new(|_| None));
    let mut p = open_params();
    p.config.model = Some("gpt-5.5-mini".into());
    let mut s = open_with(&d, p).await;
    turn_and_title(&mut s, "hello").await;
    // The fake reports `gpt-5.5-codex` as the thread's model whatever was
    // asked; the session's model is what `thread/start` returned.
    assert_eq!(title_thread_start(&world)["model"], json!("gpt-5.5-codex"));
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn a_request_past_its_time_limit_is_interrupted_quietly() {
    let (d, world) = driver();
    *world.title_script.lock().unwrap() = "title-hang".into();
    let mut s = open_with(&d, params_with(json!({"title_timeout_secs": 0.3}))).await;
    let mut events = s.turn(text("transcript: plain")).await;
    events.extend(settle(&d, &mut s).await);
    assert!(titles(&events).is_empty(), "{events:?}");
    assert_eq!(turn_stop(&events), StopReason::EndTurn);
    assert_eq!(turn_usage(&events).unwrap().tokens, Some(plain_tokens()));
    assert_eq!(world.title_calls("turn/interrupt").len(), 1);
    assert_eq!(world.title_calls("thread/unsubscribe").len(), 1);
    // The session's turn was never interrupted.
    assert!(world.calls("turn/interrupt").is_empty());
    // And the session goes on.
    let next = s.turn(text("transcript: plain")).await;
    assert_eq!(turn_stop(&next), StopReason::EndTurn);
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn a_failed_request_leaves_the_turn_alone() {
    for case in ["refused", "title-failed", "title-unparsable", "title-empty"] {
        let (d, world) = driver();
        if case == "refused" {
            *world.refuse_title_thread.lock().unwrap() = true;
        } else {
            *world.title_script.lock().unwrap() = case.into();
        }
        let mut s = open_with(&d, open_params()).await;
        let mut events = s.turn(text("transcript: plain")).await;
        events.extend(settle(&d, &mut s).await);
        assert!(titles(&events).is_empty(), "{case}: {events:?}");
        assert_eq!(turn_stop(&events), StopReason::EndTurn, "{case}");
        assert_eq!(
            turn_usage(&events).unwrap().tokens,
            Some(plain_tokens()),
            "{case}"
        );
        for e in &events {
            assert!(
                !matches!(e, DriverEvent::Fatal(_) | DriverEvent::ItemUpdated(_)),
                "{case}: {e:?}"
            );
            if let DriverEvent::ItemCompleted(i) = e {
                assert_eq!(i.item.id, "msg-1", "{case}: {e:?}");
            }
        }
        // The session goes on.
        let next = s.turn(text("transcript: plain")).await;
        assert_eq!(turn_stop(&next), StopReason::EndTurn, "{case}");
        assert_eq!(s.finish().await, vec![], "{case}");
    }
}

#[tokio::test]
async fn closing_the_session_stops_a_running_request() {
    let (d, world) = driver();
    *world.title_script.lock().unwrap() = "title-hang".into();
    let mut s = open_with(&d, open_params()).await;
    s.turn(text("transcript: plain")).await;
    eventually("the title turn to start", || {
        world.title_calls("turn/start").len() == 1
    })
    .await;
    assert_eq!(d.running_title_requests(), 1);
    let session = s.session.take().unwrap();
    session.close().await.unwrap();
    eventually("the title request to stop", || {
        d.running_title_requests() == 0
    })
    .await;
    assert_eq!(
        world.launches.load(Ordering::SeqCst),
        world.kills.load(Ordering::SeqCst)
    );
    // It neither named the session nor interrupted anything on its way out.
    let mut events = Vec::new();
    while let Ok(e) = s.rx.try_recv() {
        events.push(e);
    }
    assert!(titles(&events).is_empty(), "{events:?}");
    assert!(world.title_calls("turn/interrupt").is_empty());
}

#[tokio::test]
async fn a_first_prompt_without_text_asks_nothing() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let file = serde_json::from_value(json!({"type": "file", "path": "/w/a.rs"})).unwrap();
    s.turn(vec![file]).await;
    s.turn(text("now with text")).await;
    settle(&d, &mut s).await;
    assert!(world.title_calls("thread/start").is_empty());
    assert_eq!(s.finish().await, vec![]);
}
