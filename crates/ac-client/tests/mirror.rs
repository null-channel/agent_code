//! The session mirror against hand-built event sequences.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_client::{Applied, SessionMirror, SessionUpdate, SyncState};
use ac_protocol::model::{ItemBody, ItemStatus, RequestStatus, SessionStatus};
use ac_protocol::sync::{SessionItemsResult, SessionSubscribeResult};
use ac_protocol::{ItemId, SessionId, TurnId};
use common::*;
use serde_json::{Value, json};

fn synced(sid: &SessionId, last_seq: u64) -> SessionMirror {
    let mut m = SessionMirror::new(sid.clone());
    let snap: SessionSubscribeResult =
        serde_json::from_value(empty_snapshot(sid, last_seq)).unwrap();
    assert_eq!(m.apply_subscribe_result(&snap), Applied::Changed);
    m
}

fn apply(
    m: &mut SessionMirror,
    sid: &SessionId,
    seq: Option<u64>,
    kind: &str,
    data: Value,
) -> Applied {
    m.apply_event(&ev(sid, seq, kind, data))
}

fn tid(s: &str) -> TurnId {
    TurnId::parse(s).unwrap()
}

fn iid(s: &str) -> ItemId {
    ItemId::parse(s).unwrap()
}

fn text_of(m: &SessionMirror, id: &str) -> String {
    match &m.item(&iid(id)).unwrap().body {
        ItemBody::AgentMessage(a) => a.text.clone(),
        other => panic!("not a message: {other:?}"),
    }
}

#[test]
fn a_turn_streams_into_a_complete_view() {
    let sid = sid();
    let mut m = synced(&sid, 0);
    assert_eq!(m.sync_state(), &SyncState::Synced);
    let t = turn(&sid, "trn_1", 0, "running");
    apply(&mut m, &sid, Some(1), "turn.started", json!({"turn": t}));
    apply(
        &mut m,
        &sid,
        Some(2),
        "session.updated",
        json!({"status": "running"}),
    );
    let msg = message("itm_1", "trn_1", "", "in_progress", 1);
    apply(&mut m, &sid, Some(3), "item.started", json!({"item": msg}));
    apply(
        &mut m,
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_1", "channel": "text", "text": "Hel"}),
    );
    apply(
        &mut m,
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_1", "channel": "text", "text": "lo"}),
    );
    assert_eq!(text_of(&m, "itm_1"), "Hello");
    assert_eq!(m.in_progress().count(), 1);
    apply(
        &mut m,
        &sid,
        None,
        "usage.updated",
        json!({"turn_id": "trn_1", "usage": {"tool_calls": 2}}),
    );
    assert_eq!(m.live_usage().unwrap().tool_calls, Some(2));
    apply(
        &mut m,
        &sid,
        None,
        "rate_limit.updated",
        json!({"info": {"status": "warning", "used_fraction": 0.9}}),
    );
    assert_eq!(
        m.session()
            .unwrap()
            .rate_limit
            .as_ref()
            .unwrap()
            .used_fraction,
        Some(0.9)
    );
    // item.updated replaces the body (complete) and nothing else.
    let body =
        json!({"item_id": "itm_1", "patch": {"body": {"kind": "agent_message", "text": "Hello!"}}});
    assert_eq!(
        apply(&mut m, &sid, None, "item.updated", body),
        Applied::Changed
    );
    assert_eq!(text_of(&m, "itm_1"), "Hello!");
    let req = permission("req_1", &sid, "trn_1", "open");
    apply(
        &mut m,
        &sid,
        Some(4),
        "request.opened",
        json!({"request": req}),
    );
    assert_eq!(m.open_requests().count(), 1);
    let req = permission("req_1", &sid, "trn_1", "resolved");
    apply(
        &mut m,
        &sid,
        Some(5),
        "request.resolved",
        json!({"request": req}),
    );
    assert_eq!(m.open_requests().count(), 0);
    assert_eq!(m.requests()[0].status, RequestStatus::Resolved);
    let done = message("itm_1", "trn_1", "Hello, world", "completed", 1);
    apply(
        &mut m,
        &sid,
        Some(6),
        "item.completed",
        json!({"item": done}),
    );
    assert_eq!(text_of(&m, "itm_1"), "Hello, world");
    assert_eq!(m.in_progress().count(), 0);
    // A delta after completion does nothing.
    let late = apply(
        &mut m,
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_1", "channel": "text", "text": "x"}),
    );
    assert_eq!(late, Applied::Unchanged);
    apply(
        &mut m,
        &sid,
        Some(7),
        "checkpoint.created",
        json!({"turn_id": "trn_1", "position": "after", "checkpoint": "abc"}),
    );
    assert_eq!(
        m.turns()[0].checkpoint.as_ref().unwrap().after.as_deref(),
        Some("abc")
    );
    let mut t = turn(&sid, "trn_1", 0, "completed");
    t.checkpoint = m.turns()[0].checkpoint.clone();
    apply(&mut m, &sid, Some(8), "turn.completed", json!({"turn": t}));
    apply(
        &mut m,
        &sid,
        Some(9),
        "session.updated",
        json!({"status": "idle", "usage": {"tool_calls": 2}}),
    );
    assert!(m.running_turn().is_none());
    assert_eq!(m.status(), Some(&SessionStatus::Idle));
    assert_eq!(m.usage().unwrap().tool_calls, Some(2));
    assert_eq!(m.last_seq(), Some(9));
    assert_eq!(m.session().unwrap().last_seq, 9);
}

#[test]
fn unknown_event_types_and_item_kinds_are_skipped_but_advance_the_cursor() {
    let sid = sid();
    let mut m = synced(&sid, 0);
    apply(
        &mut m,
        &sid,
        Some(1),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    );
    assert_eq!(
        apply(&mut m, &sid, Some(2), "turn.teleported", json!({"x": 1})),
        Applied::Skipped
    );
    assert_eq!(
        apply(&mut m, &sid, None, "aura.shimmer", json!({})),
        Applied::Skipped
    );
    assert_eq!(m.last_seq(), Some(2));
    // Item of an unknown kind: kept as a placeholder.
    let odd = unknown_item("itm_x", "trn_1", "in_progress", 1);
    assert_eq!(
        apply(&mut m, &sid, Some(3), "item.started", json!({"item": odd})),
        Applied::Changed
    );
    let held = m.item(&iid("itm_x")).unwrap();
    assert!(!held.body.is_known());
    assert_eq!(held.body.tag(), "hologram");
    // Deltas and patches cannot apply to it; they do not fail.
    let d = apply(
        &mut m,
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_x", "channel": "text", "text": "a"}),
    );
    assert_eq!(d, Applied::Unchanged);
    let p = json!({"item_id": "itm_x", "patch": {"body": {"kind": "agent_message", "text": "a"}}});
    assert_eq!(
        apply(&mut m, &sid, None, "item.updated", p),
        Applied::Unchanged
    );
    // An unparseable event still advances the cursor.
    let update = SessionUpdate::Skipped {
        seq: Some(4),
        error: "bad".into(),
    };
    assert_eq!(m.apply_update(&update), Applied::Skipped);
    assert_eq!(m.last_seq(), Some(4));
    let done = unknown_item("itm_x", "trn_1", "completed", 1);
    apply(
        &mut m,
        &sid,
        Some(5),
        "item.completed",
        json!({"item": done}),
    );
    assert_eq!(m.item(&iid("itm_x")).unwrap().status, ItemStatus::Completed);
    assert_eq!(m.items(&tid("trn_1")).count(), 1);
}

#[test]
fn items_may_start_in_a_completed_turn() {
    let sid = sid();
    let mut m = synced(&sid, 0);
    apply(
        &mut m,
        &sid,
        Some(1),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    );
    apply(
        &mut m,
        &sid,
        Some(2),
        "turn.completed",
        json!({"turn": turn(&sid, "trn_1", 0, "completed")}),
    );
    let late = message("itm_9", "trn_1", "background note", "in_progress", 5);
    assert_eq!(
        apply(&mut m, &sid, Some(3), "item.started", json!({"item": late})),
        Applied::Changed
    );
    apply(
        &mut m,
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_9", "channel": "text", "text": "!"}),
    );
    assert_eq!(m.item_ids(&tid("trn_1")), &[iid("itm_9")]);
    assert_eq!(text_of(&m, "itm_9"), "background note!");
    assert!(m.running_turn().is_none());
    assert_eq!(m.in_progress().count(), 1);
}

#[test]
fn rewound_turns_stay_marked() {
    let sid = sid();
    let mut m = synced(&sid, 0);
    for (i, id) in ["trn_1", "trn_2", "trn_3"].iter().enumerate() {
        let seq = i as u64 * 2;
        let index = u32::try_from(i).unwrap();
        apply(
            &mut m,
            &sid,
            Some(seq + 1),
            "turn.started",
            json!({"turn": turn(&sid, id, index, "running")}),
        );
        apply(
            &mut m,
            &sid,
            Some(seq + 2),
            "turn.completed",
            json!({"turn": turn(&sid, id, index, "completed")}),
        );
    }
    let r = apply(
        &mut m,
        &sid,
        Some(7),
        "turns.rewound",
        json!({"turn_ids": ["trn_2", "trn_3"], "rewound_at": ts(50)}),
    );
    assert_eq!(r, Applied::Changed);
    let rewound: Vec<bool> = m.turns().iter().map(|t| t.is_rewound()).collect();
    assert_eq!(rewound, [false, true, true]);
    // The next turn takes the next index and sorts last.
    apply(
        &mut m,
        &sid,
        Some(8),
        "turn.started",
        json!({"turn": turn(&sid, "trn_4", 3, "running")}),
    );
    assert_eq!(m.turns().last().unwrap().id, tid("trn_4"));
    assert!(!m.turns().last().unwrap().is_rewound());
}

#[test]
fn duplicates_are_ignored_and_gaps_need_a_resync() {
    let sid = sid();
    let mut m = synced(&sid, 3);
    assert_eq!(
        apply(
            &mut m,
            &sid,
            Some(2),
            "turn.started",
            json!({"turn": turn(&sid, "trn_1", 0, "running")})
        ),
        Applied::Duplicate
    );
    assert!(m.turns().is_empty());
    let gap = apply(
        &mut m,
        &sid,
        Some(6),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    );
    assert_eq!(gap, Applied::NeedsResync);
    assert_eq!(
        m.sync_state(),
        &SyncState::Gap {
            expected: 4,
            got: 6
        }
    );
    assert_eq!(m.last_seq(), Some(3));
    // A replay from the cursor repairs it.
    let events = vec![
        ev(
            &sid,
            Some(4),
            "turn.started",
            json!({"turn": turn(&sid, "trn_1", 0, "running")}),
        ),
        ev(
            &sid,
            Some(5),
            "item.started",
            json!({"item": message("itm_1", "trn_1", "", "in_progress", 1)}),
        ),
    ];
    let in_flight = vec![message("itm_1", "trn_1", "partial", "in_progress", 1)];
    let r: SessionSubscribeResult = serde_json::from_value(replay(&events, &in_flight, 5)).unwrap();
    assert_eq!(m.apply_subscribe_result(&r), Applied::Changed);
    assert_eq!(m.sync_state(), &SyncState::Synced);
    assert_eq!(text_of(&m, "itm_1"), "partial");
    assert_eq!(m.last_seq(), Some(5));
}

#[test]
fn sync_lost_waits_for_a_resubscribe() {
    let sid = sid();
    let mut m = synced(&sid, 0);
    assert_eq!(
        apply(&mut m, &sid, None, "sync.lost", json!({"reason": "slow"})),
        Applied::NeedsResync
    );
    assert_eq!(m.sync_state(), &SyncState::Lost);
    let r: SessionSubscribeResult = serde_json::from_value(replay(&[], &[], 0)).unwrap();
    m.apply_subscribe_result(&r);
    assert_eq!(m.sync_state(), &SyncState::Synced);
    // Or a snapshot.
    apply(&mut m, &sid, None, "sync.lost", json!({}));
    let snap: SessionSubscribeResult = serde_json::from_value(empty_snapshot(&sid, 10)).unwrap();
    m.apply_subscribe_result(&snap);
    assert_eq!(m.sync_state(), &SyncState::Synced);
    assert_eq!(m.last_seq(), Some(10));
}

#[test]
fn nothing_applies_before_a_snapshot_or_to_another_session() {
    let sid = sid();
    let mut m = SessionMirror::new(sid.clone());
    assert_eq!(m.sync_state(), &SyncState::Empty);
    assert_eq!(
        apply(
            &mut m,
            &sid,
            Some(1),
            "turn.started",
            json!({"turn": turn(&sid, "trn_1", 0, "running")})
        ),
        Applied::NotSynced
    );
    let r: SessionSubscribeResult = serde_json::from_value(replay(&[], &[], 0)).unwrap();
    assert_eq!(m.apply_subscribe_result(&r), Applied::NotSynced);
    let mut m = synced(&sid, 0);
    let other = common::sid();
    assert_eq!(
        apply(
            &mut m,
            &other,
            Some(1),
            "turn.started",
            json!({"turn": turn(&other, "trn_1", 0, "running")})
        ),
        Applied::WrongSession
    );
    let unknown_mode: SessionSubscribeResult =
        serde_json::from_value(json!({"mode": "diff", "last_seq": 3})).unwrap();
    assert_eq!(
        m.apply_subscribe_result(&unknown_mode),
        Applied::NeedsResync
    );
}

#[test]
fn a_partial_oldest_turn_pages_backwards() {
    let sid = sid();
    let mut m = SessionMirror::new(sid.clone());
    // The snapshot holds turn 1 completely and only the newest item of
    // turn 0.
    let snap = json!({
        "mode": "snapshot", "session": session_json(&sid),
        "turns": [turn(&sid, "trn_0", 0, "completed"), turn(&sid, "trn_1", 1, "running")],
        "items": [
            message("itm_03", "trn_0", "c", "completed", 3),
            message("itm_10", "trn_1", "d", "completed", 10),
        ],
        "requests": [permission("req_1", &sid, "trn_1", "open")],
        "in_flight": [message("itm_11", "trn_1", "e", "in_progress", 11)],
        "last_seq": 20, "has_older": true,
    });
    m.apply_subscribe_result(&serde_json::from_value(snap).unwrap());
    assert!(m.has_older());
    assert_eq!(m.oldest_item(), Some(&iid("itm_03")));
    let params = m.older_page_params(Some(10)).unwrap();
    assert_eq!(params.before_item, Some(iid("itm_03")));
    assert_eq!(params.before_turn, None);
    assert_eq!(params.limit, Some(10));
    // First page: the rest of turn 0, still more before it.
    let page: SessionItemsResult = serde_json::from_value(json!({
        "turns": [turn(&sid, "trn_0", 0, "completed")],
        "items": [message("itm_01", "trn_0", "a", "completed", 1), message("itm_02", "trn_0", "b", "completed", 2)],
        "requests": [permission("req_0", &sid, "trn_0", "resolved")],
        "has_older": true,
    }))
    .unwrap();
    m.apply_page(&page);
    assert_eq!(
        m.item_ids(&tid("trn_0")),
        &[iid("itm_01"), iid("itm_02"), iid("itm_03")]
    );
    assert_eq!(m.requests().len(), 2);
    assert_eq!(m.requests()[0].id.as_str(), "req_0");
    // Second page: the first item of turn 0, and nothing older.
    let params = m.older_page_params(None).unwrap();
    assert_eq!(params.before_item, Some(iid("itm_01")));
    let older = SessionItemsResult {
        turns: vec![],
        items: vec![message("itm_00", "trn_0", "z", "completed", 0)],
        requests: vec![],
        has_older: false,
    };
    m.apply_page(&older);
    assert!(!m.has_older());
    assert!(m.older_page_params(None).is_none());
    assert_eq!(m.item_ids(&tid("trn_0"))[0], iid("itm_00"));
    // A page never overrides newer state already held.
    let stale = SessionItemsResult {
        turns: vec![turn(&sid, "trn_1", 1, "completed")],
        items: vec![message("itm_10", "trn_1", "old text", "completed", 10)],
        requests: vec![],
        has_older: false,
    };
    m.apply_page(&stale);
    assert!(m.running_turn().is_some());
    assert_eq!(text_of(&m, "itm_10"), "d");
    // In-flight items sit after older items of their turn.
    assert_eq!(m.item_ids(&tid("trn_1")), &[iid("itm_10"), iid("itm_11")]);
}

#[test]
fn in_flight_items_merge_by_creation_time() {
    let sid = sid();
    let mut m = SessionMirror::new(sid.clone());
    let snap = json!({
        "mode": "snapshot", "session": session_json(&sid),
        "turns": [turn(&sid, "trn_1", 0, "running")],
        "items": [message("itm_1", "trn_1", "a", "completed", 1), message("itm_3", "trn_1", "c", "completed", 3)],
        "requests": [],
        "in_flight": [message("itm_2", "trn_1", "b", "in_progress", 2)],
        "last_seq": 5, "has_older": false,
    });
    m.apply_subscribe_result(&serde_json::from_value(snap).unwrap());
    assert_eq!(
        m.item_ids(&tid("trn_1")),
        &[iid("itm_1"), iid("itm_2"), iid("itm_3")]
    );
}
