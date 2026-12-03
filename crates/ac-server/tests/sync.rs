//! Subscriptions and sync: several clients, replay, snapshot, backpressure,
//! paging and size limits (protocol.md section 8).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::methods::{
    SessionItem, SessionItemParams, SessionItems, SessionItemsParams, SessionSubscribe,
    SessionSubscribeParams, SessionSubscribeResult, TurnStart, TurnStartParams,
};
use ac_protocol::model::{
    ContentBlock, ImageBlock, ItemBody, OptionResolution, Resolution, TextBlock, ToolContent,
};
use ac_protocol::sync::SubscribeWindow;
use ac_server::Limits;
use ac_server::testing::TestServer;
use ac_store::EventRetention;
use common::*;

fn durable(events: &[Event]) -> Vec<(u64, String)> {
    events
        .iter()
        .filter_map(|e| e.seq.map(|s| (s, e.event_type().to_owned())))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn two_clients_see_the_same_events() {
    let ts = TestServer::start().await.unwrap();
    let mut a = ts.client().await.unwrap();
    let mut b = ts.client().await.unwrap();
    let s = create(&ts, &mut a, "mock").await;
    subscribe(&mut a, &s.id, None).await;
    subscribe(&mut b, &s.id, None).await;
    let ea = run_turn(&mut a, &s.id, "script: command").await;
    let eb = b.until("turn.completed").await.unwrap();
    assert_eq!(durable(&ea), durable(&eb));
    assert_eq!(types(&ea), types(&eb));
    assert_eq!(ea, eb);
}

#[tokio::test(start_paused = true)]
async fn a_request_opened_for_one_client_is_answered_by_another() {
    let ts = TestServer::start().await.unwrap();
    let mut a = ts.client().await.unwrap();
    let s = create(&ts, &mut a, "mock").await;
    subscribe(&mut a, &s.id, None).await;
    start(&mut a, &s.id, "script: permission").await;
    a.until("request.opened").await.unwrap();

    // B joins later: the snapshot carries the open request.
    let mut b = ts.client().await.unwrap();
    let snap = subscribe(&mut b, &s.id, None).await;
    let SessionSubscribeResult::Snapshot(snap) = snap else {
        panic!("expected a snapshot")
    };
    let req = snap
        .requests
        .iter()
        .find(|r| r.status == ac_protocol::model::RequestStatus::Open)
        .unwrap()
        .clone();
    assert_eq!(snap.in_flight.len(), 1, "the tool call is in progress");
    respond(
        &mut b,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    let ea = a.until("turn.completed").await.unwrap();
    let resolved = ea
        .iter()
        .find_map(|e| match &e.payload {
            EventPayload::RequestResolved(d) => Some(d.request.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(resolved.resolved_by.unwrap().client, "agentcode.test");
    b.until("turn.completed").await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn reconnect_mid_stream_replays_with_partial_text() {
    let ts = TestServer::start().await.unwrap();
    let mut a = ts.client().await.unwrap();
    let s = create(&ts, &mut a, "mock").await;
    subscribe(&mut a, &s.id, None).await;
    start(&mut a, &s.id, "script: slow").await;
    let seen = a
        .events_until(|e| matches!(e.payload, EventPayload::ItemDelta(_)))
        .await
        .unwrap();
    let last_seq = seen.iter().filter_map(|e| e.seq).max().unwrap();
    drop(a);
    // The stream goes on while nobody listens.
    tokio::time::sleep(Duration::from_secs(3)).await;

    let mut b = ts.client().await.unwrap();
    let r = subscribe(&mut b, &s.id, Some(last_seq)).await;
    let SessionSubscribeResult::Replay(replay) = r else {
        panic!("expected a replay")
    };
    assert!(replay.events.iter().all(|e| e.seq.unwrap() > last_seq));
    assert_eq!(replay.in_flight.len(), 1);
    let ItemBody::AgentMessage(partial) = &replay.in_flight[0].body else {
        panic!("expected the agent message in flight")
    };
    assert!(partial.text.len() > 8, "text accumulated while away");
    let mut text = partial.text.clone();
    let item_id = replay.in_flight[0].id.clone();
    let rest = b.until("item.completed").await.unwrap();
    for e in &rest {
        if let EventPayload::ItemDelta(d) = &e.payload {
            assert_eq!(d.item_id, item_id);
            text.push_str(&d.text);
        }
    }
    let ItemBody::AgentMessage(done) = &completed_items(&rest)[0].body else {
        panic!()
    };
    assert_eq!(text, done.text);
}

#[tokio::test(start_paused = true)]
async fn pruned_or_future_cursors_get_a_snapshot() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "one").await;
    run_turn(&mut c, &s.id, "two").await;
    ts.server
        .store()
        .prune_events(EventRetention {
            before: ac_protocol::Timestamp::from_unix_millis(
                ac_protocol::Timestamp::now().unix_millis() + 86_400_000,
            )
            .unwrap(),
            keep_latest: 2,
        })
        .await
        .unwrap();
    let mut d = ts.client().await.unwrap();
    assert!(matches!(
        subscribe(&mut d, &s.id, Some(1)).await,
        SessionSubscribeResult::Snapshot(_)
    ));
    assert!(matches!(
        subscribe(&mut d, &s.id, Some(10_000)).await,
        SessionSubscribeResult::Snapshot(_)
    ));
    let SessionSubscribeResult::Snapshot(snap) = subscribe(&mut d, &s.id, None).await else {
        panic!()
    };
    assert_eq!(snap.turns.len(), 2);
    assert_eq!(snap.last_seq, snap.session.last_seq);
    // A cursor at the head replays nothing.
    let r = subscribe(&mut d, &s.id, Some(snap.last_seq)).await;
    let SessionSubscribeResult::Replay(r) = r else {
        panic!()
    };
    assert!(r.events.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_slow_consumer_gets_sync_lost_and_recovers() {
    let limits = Limits {
        outbound_queue: 6,
        ..Limits::default()
    };
    let ts = TestServer::builder().limits(limits).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let id = c
        .send(
            "turn/start",
            serde_json::to_value(TurnStartParams {
                session_id: s.id.clone(),
                input: text("script: long"),
                idempotency_key: None,
            })
            .unwrap(),
        )
        .await
        .unwrap();
    // Do not read while the turn runs.
    tokio::time::sleep(Duration::from_secs(30)).await;
    c.response(&id).await.unwrap();
    let events = c.until("sync.lost").await.unwrap();
    let last = events.iter().filter_map(|e| e.seq).max().unwrap_or(0);
    // Nothing more for that session arrives until it resubscribes.
    tokio::time::sleep(Duration::from_secs(1)).await;
    c.poll().unwrap();
    assert!(c.take_events().is_empty());
    let r = subscribe(&mut c, &s.id, Some(last)).await;
    let turns = match r {
        SessionSubscribeResult::Replay(r) => r
            .events
            .iter()
            .filter(|e| e.event_type() == "turn.completed")
            .count(),
        SessionSubscribeResult::Snapshot(s) => s.turns.len(),
        _ => 0,
    };
    assert_eq!(turns, 1);
    // And it is live again.
    let events = run_turn(&mut c, &s.id, "again").await;
    assert_eq!(agent_texts(&events), vec!["You said: again"]);
}

#[tokio::test(start_paused = true)]
async fn items_are_paged_with_one_cursor() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    for i in 0..5 {
        run_turn(&mut c, &s.id, &format!("prompt {i}")).await;
    }
    let snap = c
        .call::<SessionSubscribe>(SessionSubscribeParams {
            session_id: s.id.clone(),
            after_seq: None,
            window: Some(SubscribeWindow {
                turns: Some(2),
                max_bytes: None,
            }),
        })
        .await
        .unwrap();
    let SessionSubscribeResult::Snapshot(snap) = snap else {
        panic!()
    };
    assert_eq!(snap.turns.len(), 2);
    assert!(snap.has_older);
    let mut items = snap.items.clone();
    let mut has_older = true;
    while has_older {
        let page = c
            .call::<SessionItems>(SessionItemsParams {
                session_id: s.id.clone(),
                before_turn: None,
                before_item: Some(items[0].id.clone()),
                limit: Some(1),
            })
            .await
            .unwrap();
        assert!(!page.items.is_empty());
        let mut older = page.items;
        older.extend(items);
        items = older;
        has_older = page.has_older;
    }
    let users = items
        .iter()
        .filter(|i| matches!(i.body, ItemBody::UserMessage(_)))
        .count();
    assert_eq!(users, 5);
    assert_eq!(items.len(), 10);
    // Neither or both cursors is invalid_params.
    let bad = c
        .call::<SessionItems>(SessionItemsParams {
            session_id: s.id.clone(),
            before_turn: None,
            before_item: None,
            limit: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        bad.rpc().unwrap().code,
        ac_protocol::ErrorCode::INVALID_PARAMS
    );
}

#[tokio::test(start_paused = true)]
async fn huge_items_stay_under_the_limits() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    // A command whose output is 3 MiB.
    let big = "x".repeat(3 * 1024 * 1024);
    let script = serde_json::json!({"steps": [
        {"op": "start", "item": {"id": "c", "kind": "tool_call",
            "tool": {"name": "bash", "kind": "execute"},
            "content": [{"type": "terminal", "command": "yes", "output": ""}]}},
        {"op": "stream", "item_id": "c", "channel": "output", "text": big},
        {"op": "complete", "item_id": "c"}
    ]});
    let events = run_turn(&mut c, &s.id, &format!("script-json:{script}")).await;
    let tool = completed_items(&events)
        .into_iter()
        .find_map(|i| match i.body {
            ItemBody::ToolCall(t) => Some(t),
            _ => None,
        })
        .unwrap();
    let ToolContent::Terminal(term) = &tool.content[0] else {
        panic!()
    };
    assert!(term.truncated);
    assert!(term.output.len() < 300 * 1024);

    // An image is left out of events and snapshots, but kept in full.
    let data = "QUJD".repeat(256 * 1024);
    let turn = c
        .call::<TurnStart>(TurnStartParams {
            session_id: s.id.clone(),
            input: vec![
                ContentBlock::Text(TextBlock {
                    text: "look".into(),
                }),
                ContentBlock::Image(ImageBlock {
                    media_type: "image/png".into(),
                    data: Some(data.clone()),
                    size: None,
                }),
            ],
            idempotency_key: None,
        })
        .await
        .unwrap();
    let events = c.until("turn.completed").await.unwrap();
    let user = completed_items(&events)
        .into_iter()
        .find(|i| i.turn_id == turn.turn_id && matches!(i.body, ItemBody::UserMessage(_)))
        .unwrap();
    let ItemBody::UserMessage(m) = &user.body else {
        panic!()
    };
    let ContentBlock::Image(img) = &m.content[1] else {
        panic!()
    };
    assert!(img.data.is_none());
    assert_eq!(img.size, Some(768 * 1024));
    let full = c
        .call::<SessionItem>(SessionItemParams {
            session_id: s.id.clone(),
            item_id: user.id.clone(),
        })
        .await
        .unwrap()
        .item;
    let ItemBody::UserMessage(m) = &full.body else {
        panic!()
    };
    assert!(
        matches!(&m.content[1], ContentBlock::Image(i) if i.data.as_deref() == Some(data.as_str()))
    );

    // A small client limit: fewer items, has_older, and under the limit.
    let max = 64 * 1024;
    let id = c
        .send(
            "session/subscribe",
            serde_json::to_value(SessionSubscribeParams {
                session_id: s.id.clone(),
                after_seq: None,
                window: Some(SubscribeWindow {
                    turns: None,
                    max_bytes: Some(max),
                }),
            })
            .unwrap(),
        )
        .await
        .unwrap();
    let v = c.response(&id).await.unwrap();
    assert!(serde_json::to_vec(&v).unwrap().len() as u64 <= max);
    let snap: SessionSubscribeResult = serde_json::from_value(v).unwrap();
    let SessionSubscribeResult::Snapshot(snap) = snap else {
        panic!()
    };
    assert!(snap.has_older);
    assert!(!snap.items.is_empty());
    // An image without data is refused.
    let bad = c
        .call::<TurnStart>(TurnStartParams {
            session_id: s.id.clone(),
            input: vec![ContentBlock::Image(ImageBlock {
                media_type: "image/png".into(),
                data: None,
                size: None,
            })],
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        bad.rpc().unwrap().code,
        ac_protocol::ErrorCode::INVALID_PARAMS
    );
}

#[tokio::test(start_paused = true)]
async fn session_item_for_a_huge_item_in_progress_stays_under_the_frame_limit() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    // A 2 MiB prompt, then 18 MiB of output (nine times the conversation
    // history), still in progress, while a request holds the turn.
    let big = "y".repeat(2 * 1024 * 1024);
    run_turn(&mut c, &s.id, &big).await;
    let stream = serde_json::json!({"op": "stream", "item_id": "c", "channel": "output",
        "text": "{history}", "chunk": 1024 * 1024});
    let mut steps = vec![serde_json::json!(
        {"op": "start", "item": {"id": "c", "kind": "tool_call",
            "tool": {"name": "bash", "kind": "execute"},
            "content": [{"type": "terminal", "command": "yes", "output": ""}]}})];
    steps.extend(std::iter::repeat_n(stream, 9));
    steps.push(serde_json::json!(
        {"op": "request",
         "request": {"id": "p1", "liveness": "live", "kind": "permission",
                     "permission": {"title": "Go on?", "options": [
                       {"id": "allow", "label": "Allow", "kind": "allow_once"}]}}}));
    let script = serde_json::json!({ "steps": steps });
    start(&mut c, &s.id, &format!("script-json:{script}")).await;
    let events = c.until("request.opened").await.unwrap();
    let item_id = events
        .iter()
        .find_map(|e| match &e.payload {
            EventPayload::ItemStarted(d) if matches!(d.item.body, ItemBody::ToolCall(_)) => {
                Some(d.item.id.clone())
            }
            _ => None,
        })
        .unwrap();
    let id = c
        .send(
            "session/item",
            serde_json::to_value(SessionItemParams {
                session_id: s.id.clone(),
                item_id,
            })
            .unwrap(),
        )
        .await
        .unwrap();
    let v = c.response(&id).await.expect("a result, not an error");
    assert!(serde_json::to_vec(&v).unwrap().len() < ac_protocol::framing::MAX_MESSAGE_BYTES);
    let output = v["item"]["content"][0]["output"].as_str().unwrap();
    assert!(output.contains("yyyy") && output.contains("omitted"));
    assert_eq!(v["item"]["content"][0]["truncated"], true);
}
