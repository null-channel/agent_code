//! One test for each item an independent review left open in the server.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::common;
use crate::common::wrap::Wrap;
use crate::common::*;
use ac_driver_api::protocol::DriverError;
use ac_protocol::events::EventPayload;
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::model::{
    ItemBody, ItemStatus, OptionResolution, RequestBody, RequestStatus, Resolution, TurnStatus,
};
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{ErrorCode, SessionId};
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use ac_server::{Limits, PeerInfo};
use serde_json::json;

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

fn wrapped(limits: Limits) -> (Arc<Wrap>, ac_server::testing::TestServerBuilder) {
    let wrap = Wrap::new("wrap");
    let b = TestServer::builder()
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .agent(
            AgentDefinition::new("w-restart", "wrap", "W").with_settings(
                json!({"config_effects": {"model": "restart_required"}})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .limits(limits);
    (wrap, b)
}

/// The permission script with its description replaced by `text`.
fn permission_with(text: &str) -> String {
    let script = ac_driver_api::mock::library::get("permission").unwrap();
    let json = serde_json::to_string(&script)
        .unwrap()
        .replace("Deletes the build directory.", text);
    format!("script-json: {json}")
}

#[tokio::test(start_paused = true)]
async fn a_failed_interrupt_closes_the_driver_session_before_the_next_turn() {
    let (wrap, b) = wrapped(Limits::default());
    let ts = b.start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: interrupt").await;
    *wrap.hooks.interrupt_error.lock().unwrap() = Some(DriverError::InvalidState {
        message: "the harness is wedged".into(),
    });
    let r = c
        .request("turn/interrupt", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert!(r["turn_id"].is_string());
    let events = c.until("turn.completed").await.unwrap();
    assert_eq!(turn_completed(&events).status, TurnStatus::Interrupted);
    assert_eq!(wrap.hooks.closes.load(Ordering::SeqCst), 1, "closed");
    *wrap.hooks.interrupt_error.lock().unwrap() = None;
    // The next turn runs on a fresh (resumed) driver session.
    let events = run_turn(&mut c, &s.id, "again").await;
    assert_eq!(agent_texts(&events), vec!["You said: again"]);
    assert_eq!(wrap.hooks.opens.load(Ordering::SeqCst), 2, "reopened");
}

#[tokio::test(start_paused = true)]
async fn request_bodies_and_turn_errors_are_bounded_when_stored() {
    let limits = Limits {
        request_bytes: 2048,
        error_bytes: 1024,
        ..Limits::default()
    };
    let ts = TestServer::builder().limits(limits).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let huge = "x".repeat(100_000);
    start(&mut c, &s.id, &permission_with(&huge)).await;
    let events = c.until("request.opened").await.unwrap();
    let req = opened_request(&events).unwrap();
    assert!(serde_json::to_string(&req.body).unwrap().len() <= 2048 + 512);
    let RequestBody::Permission(p) = &req.body else {
        panic!("a permission request")
    };
    assert!(
        p.permission
            .description
            .as_ref()
            .unwrap()
            .contains("omitted")
    );
    // The option ids are intact, so it can still be answered.
    let r = respond(
        &mut c,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(r.status, RequestStatus::Resolved);
    c.until("turn.completed").await.unwrap();
    // A failing turn's error text is bounded too.
    let script = json!({"steps": [{"op": "fail", "message": "e".repeat(50_000)}]});
    let events = run_turn(&mut c, &s.id, &format!("script-json: {script}")).await;
    let turn = turn_completed(&events);
    assert_eq!(turn.status, TurnStatus::Failed);
    assert!(turn.error.unwrap().len() <= 1100);
}

#[tokio::test(start_paused = true)]
async fn a_snapshot_never_exceeds_the_frame_limit_however_small_the_budget() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    for i in 0..3 {
        run_turn(&mut c, &s.id, &format!("turn {i}")).await;
    }
    // A request left open, and an item in progress.
    start(&mut c, &s.id, &permission_with(&"d".repeat(10_000))).await;
    c.until("request.opened").await.unwrap();
    let mut d = ts.client().await.unwrap();
    for max in [1u64, 100, 2000, 5000] {
        let r = d
            .request(
                "session/subscribe",
                json!({"session_id": s.id, "window": {"max_bytes": max}}),
            )
            .await
            .unwrap();
        let len = serde_json::to_vec(&r).unwrap().len();
        assert!(len <= MAX_MESSAGE_BYTES, "{len}");
        assert_eq!(r["mode"], "snapshot");
        assert_eq!(
            r["requests"].as_array().unwrap().len(),
            1,
            "open requests stay"
        );
        if max < 1000 {
            assert_eq!(r["has_older"], true);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_fork_removes_the_worktree_it_made() {
    let repo = common::git::Repo::new();
    let wrap = Wrap::new("wrap");
    let ts = repo
        .server()
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "one").await;
    let worktrees = repo.data.join("worktrees");
    wrap.hooks.fail_next_open.store(true, Ordering::SeqCst);
    let e = c
        .request(
            "session/fork",
            json!({"session_id": s.id, "workspace": {"mode": "worktree"}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::DRIVER_ERROR, "{e:?}");
    let left: Vec<_> = std::fs::read_dir(&worktrees)
        .map(|d| d.filter_map(Result::ok).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    let wt = repo.git(&["worktree", "list", "--porcelain"]);
    assert_eq!(wt.matches("worktree ").count(), 1, "{wt}");
    let list = c.request("session/list", json!({})).await.unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_dead_driver_completes_items_outside_any_running_turn() {
    let (wrap, b) = wrapped(Limits::default());
    let ts = b.start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w-restart").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "one").await;
    // The driver reopens and emits an item with no turn running: it joins
    // the last turn, in progress.
    wrap.hooks.items_after_ready.store(1, Ordering::SeqCst);
    c.request(
        "session/set_config",
        json!({"session_id": s.id, "key": "model", "value": "mock-large"}),
    )
    .await
    .unwrap();
    c.until("item.started").await.unwrap();
    let store = ts.server.store().clone();
    assert_eq!(
        store.in_progress_items(s.id.clone()).await.unwrap().len(),
        1
    );
    // The driver dies.
    wrap.hooks.kill.notify_waiters();
    let events = c.until("item.completed").await.unwrap();
    let item = completed_items(&events).pop().unwrap();
    assert_eq!(item.status, ItemStatus::Cancelled);
    assert!(
        store
            .in_progress_items(s.id.clone())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_commit_reloads_the_actor_from_the_store() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: permission").await;
    let req = opened_request(&c.until("request.opened").await.unwrap()).unwrap();
    // The session disappears underneath the actor.
    ts.server
        .store()
        .delete_session(s.id.clone())
        .await
        .unwrap();
    let e = respond(
        &mut c,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&e), ErrorCode::NOT_FOUND);
    // The actor took the store's word instead of carrying on: the session is
    // gone, not served from memory.
    let e = c
        .request("session/get", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::NOT_FOUND);
}

async fn other_client(ts: &TestServer) -> TestClient {
    let mut c = ts.raw_client(PeerInfo::trusted_local());
    c.initialize(None).await.unwrap();
    c
}

#[tokio::test(start_paused = true)]
async fn a_full_actor_queue_answers_busy() {
    let limits = Limits {
        actor_queue: 1,
        ..Limits::default()
    };
    let (wrap, b) = wrapped(limits);
    let ts = b.start().await.unwrap();
    let mut a = ts.client().await.unwrap();
    let s = create(&ts, &mut a, "w").await;
    wrap.hooks.stall_set_config.store(true, Ordering::SeqCst);
    let id = a
        .send(
            "session/set_config",
            json!({"session_id": s.id, "key": "effort", "value": "high"}),
        )
        .await
        .unwrap();
    wrap.hooks.entered.notified().await;
    // The actor is busy: one command fits in its queue, the next is refused.
    let mut b1 = other_client(&ts).await;
    let queued = b1
        .send("session/get", json!({"session_id": s.id}))
        .await
        .unwrap();
    tokio::task::yield_now().await;
    let mut b2 = other_client(&ts).await;
    let e = b2
        .request("session/get", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::CONFLICT);
    wrap.hooks.stall_set_config.store(false, Ordering::SeqCst);
    wrap.hooks.release.notify_one();
    a.response(&id).await.unwrap();
    let got = b1.response(&queued).await.unwrap();
    assert_eq!(got["session"]["id"], json!(s.id));
}

#[tokio::test(start_paused = true)]
async fn held_item_events_are_bounded() {
    let limits = Limits {
        held_events: 2,
        ..Limits::default()
    };
    let (wrap, b) = wrapped(limits);
    wrap.hooks.items_after_ready.store(5, Ordering::SeqCst);
    let ts = b.start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    // Give the forwarded items time to arrive before the first turn.
    tokio::time::sleep(Duration::from_millis(10)).await;
    let events = run_turn(&mut c, &s.id, "hi").await;
    let early = events
        .iter()
        .filter(|e| match &e.payload {
            EventPayload::ItemStarted(d) => {
                matches!(&d.item.body, ItemBody::AgentMessage(m) if m.text.starts_with("early"))
            }
            _ => false,
        })
        .count();
    assert_eq!(early, 2);
}

#[tokio::test(start_paused = true)]
async fn a_fork_copies_the_requests_of_the_turns_it_copies() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: permission").await;
    let req = opened_request(&c.until("request.opened").await.unwrap()).unwrap();
    respond(
        &mut c,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    c.until("turn.completed").await.unwrap();
    let r = c
        .request("session/fork", json!({"session_id": s.id}))
        .await
        .unwrap();
    let fork: SessionId = serde_json::from_value(r["session"]["id"].clone()).unwrap();
    let SessionSubscribeResult::Snapshot(snap) = subscribe(&mut c, &fork, None).await else {
        panic!("a snapshot")
    };
    assert_eq!(snap.requests.len(), 1);
    let copy = &snap.requests[0];
    assert_ne!(copy.id, req.id);
    assert_eq!(copy.session_id, fork);
    assert_eq!(copy.status, RequestStatus::Resolved);
    assert_eq!(copy.turn_id.as_ref(), Some(&snap.turns[0].id));
    let item = copy.item_id.as_ref().unwrap();
    assert!(snap.items.iter().any(|i| i.id == *item));
}
