#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::events::{EventPayload, ItemCompletedData, ItemDeltaData, TurnStartedData};
use ac_protocol::model::{
    DeltaChannel, Item, ItemBody, ItemStatus, Request, RequestBody, Session, SessionPatch,
    SessionStatus,
};
use ac_protocol::{ItemId, TurnId};
use ac_store::{Error, Replay, SessionBatch, Store};
use common::*;
use serde_json::json;

fn updated() -> EventPayload {
    EventPayload::SessionUpdated(SessionPatch::default())
}

async fn all_seqs(store: &Store, s: &Session) -> Vec<u64> {
    match store.events_after(s.id.clone(), 0, u64::MAX).await.unwrap() {
        Replay::Events { events, .. } => events.iter().map(|e| e.seq.unwrap()).collect(),
        other => panic!("expected events, got {other:?}"),
    }
}

async fn commit_returns_sequenced_events(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone())
        .append_event(EventPayload::TurnStarted(TurnStartedData {
            turn: t.clone(),
        }))
        .append_event(updated());
    assert_eq!(b.event_count(), 2);
    let c = store.commit(b).await.unwrap();
    assert_eq!(c.last_seq, 2);
    assert_eq!(c.session.last_seq, 2);
    let seqs: Vec<_> = c.events.iter().map(|e| e.seq.unwrap()).collect();
    assert_eq!(seqs, vec![1, 2]);
    assert_eq!(c.events[0].session_id.as_ref(), Some(&s.id));
    assert_eq!(c.events[0].event_type(), "turn.started");

    // An empty batch is a no-op that reports the current state.
    let c = store.commit(SessionBatch::new(s.id.clone())).await.unwrap();
    assert!(c.events.is_empty());
    assert_eq!(c.last_seq, 2);
}

async fn sequences_are_gapless_under_concurrency(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    let mut sessions = Vec::new();
    for _ in 0..6 {
        let s = session(&p.id);
        store.commit(SessionBatch::create(s.clone())).await.unwrap();
        sessions.push(s);
    }
    let mut tasks = Vec::new();
    // Different sessions at once, and four writers on the first session.
    for (i, s) in sessions.iter().enumerate() {
        let writers = if i == 0 { 4 } else { 1 };
        for _ in 0..writers {
            let store = store.clone();
            let sid = s.id.clone();
            tasks.push(tokio::spawn(async move {
                let mut seen = Vec::new();
                for n in 0..40 {
                    let mut b = SessionBatch::new(sid.clone());
                    for _ in 0..(n % 3 + 1) {
                        b.append_event(updated());
                    }
                    let c = store.commit(b).await.unwrap();
                    seen.extend(c.events.iter().map(|e| e.seq.unwrap()));
                }
                (sid, seen)
            }));
        }
    }
    let mut per_task = Vec::new();
    for t in tasks {
        per_task.push(t.await.unwrap());
    }
    for (_, seen) in &per_task {
        assert!(
            seen.windows(2).all(|w| w[0] < w[1]),
            "a task saw seqs out of order"
        );
    }
    for s in &sessions {
        let mut committed: Vec<u64> = per_task
            .iter()
            .filter(|(sid, _)| *sid == s.id)
            .flat_map(|(_, seen)| seen.iter().copied())
            .collect();
        committed.sort_unstable();
        let stored = all_seqs(&store, s).await;
        let n = stored.len() as u64;
        assert_eq!(stored, (1..=n).collect::<Vec<_>>(), "stored seqs have gaps");
        assert_eq!(committed, stored, "returned seqs differ from stored ones");
        let last = store.session(s.id.clone()).await.unwrap().unwrap().last_seq;
        assert_eq!(last, n);
    }
}

async fn failed_batch_leaves_nothing_behind(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone())
        .put_item(message(&t.id, "hello"))
        .patch_session(SessionPatch {
            title: Some("changed".into()),
            ..Default::default()
        })
        .append_event(updated())
        .insert_usage(usage_row(&s, Some(&t.id), 1, Default::default()))
        // The turn of this item does not exist: the commit fails here.
        .put_item(message(&TurnId::generate(), "orphan"));
    let err = store.commit(b).await.unwrap_err();
    assert!(
        matches!(err, Error::NotFound { kind: "turn", .. }),
        "{err:?}"
    );

    assert!(store.turn(t.id.clone()).await.unwrap().is_none());
    let stored = store.session(s.id.clone()).await.unwrap().unwrap();
    assert_eq!(stored.title, s.title);
    assert_eq!(stored.last_seq, 0);
    assert!(all_seqs(&store, &s).await.is_empty());
    let rows = store.usage_turns(Default::default()).await.unwrap();
    assert!(rows.items.is_empty());

    // The next successful batch starts at seq 1: no number was used up.
    let mut b = SessionBatch::new(s.id.clone());
    b.append_event(updated());
    assert_eq!(store.commit(b).await.unwrap().events[0].seq, Some(1));
}

async fn invalid_batches_are_rejected(store: Store) {
    let (p, s) = setup(&store).await;
    let other = session(&p.id);
    store
        .commit(SessionBatch::create(other.clone()))
        .await
        .unwrap();

    // Ephemeral events cannot be stored.
    let mut b = SessionBatch::new(s.id.clone());
    b.append_event(EventPayload::ItemDelta(ItemDeltaData {
        item_id: ItemId::generate(),
        channel: DeltaChannel::Text,
        text: "x".into(),
    }));
    let err = store.commit(b).await.unwrap_err();
    assert!(matches!(err, Error::NotDurable { ref event_type } if event_type == "item.delta"));

    // A turn of another session.
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(turn(&other.id, 0));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::WrongSession { .. }
    ));

    // An item whose turn belongs to another session.
    let ot = turn(&other.id, 0);
    let mut b = SessionBatch::new(other.id.clone());
    b.put_turn(ot.clone());
    store.commit(b).await.unwrap();
    let mut b = SessionBatch::new(s.id.clone());
    b.put_item(message(&ot.id, "x"));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::WrongSession { .. }
    ));

    // Duplicate turn index.
    let mut b = SessionBatch::new(other.id.clone());
    b.put_turn(turn(&other.id, 0));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::Conflict(_)
    ));

    // Unknown session.
    let ghost = session(&p.id);
    let mut b = SessionBatch::new(ghost.id.clone());
    b.append_event(updated());
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::NotFound {
            kind: "session",
            ..
        }
    ));
}

async fn session_fields_round_trip(store: Store) {
    let (_, mut s) = setup(&store).await;
    let mut b = SessionBatch::new(s.id.clone());
    b.patch_session(SessionPatch {
        status: Some(SessionStatus::Error),
        error: Some("boom".into()),
        ..Default::default()
    })
    .set_resume_token(Some(ac_protocol::driver::ResumeToken("resume-1".into())))
    .set_rate_limit(Some(
        serde_json::from_value(json!({"status": "warning", "used_fraction": 0.9})).unwrap(),
    ));
    let c = store.commit(b).await.unwrap();
    s.status = SessionStatus::Error;
    s.error = Some("boom".into());
    s.rate_limit = c.session.rate_limit.clone();
    assert!(s.rate_limit.is_some());
    assert_eq!(c.session, s);
    assert_eq!(store.session(s.id.clone()).await.unwrap().unwrap(), s);
    let token = store.resume_token(s.id.clone()).await.unwrap();
    assert_eq!(token.unwrap().0, "resume-1");
}

async fn unknown_variants_and_values_reload_losslessly(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let tid = t.id.to_string();
    let items = [
        json!({"id": ItemId::generate(), "turn_id": tid, "status": "paused_for_review",
               "created_at": "2026-11-29T22:41:07.120Z", "kind": "video_clip",
               "frames": [1, 2, 3], "meta": {"codec": "av1", "nested": [null, true]}}),
        json!({"id": ItemId::generate(), "turn_id": tid, "status": "completed",
               "created_at": "2026-11-29T22:41:07.120Z", "kind": "tool_call",
               "tool": {"name": "teleport", "kind": "quantum"},
               "input": {"any": ["json", 1.5]},
               "content": [{"type": "hologram", "truncated": false, "depth": 3},
                           {"type": "text", "text": "ok", "truncated": false}],
               "locations": []}),
        json!({"id": ItemId::generate(), "turn_id": tid, "status": "completed",
               "created_at": "2026-11-29T22:41:07.120Z", "kind": "notice",
               "level": "catastrophic", "code": "solar_flare", "text": "hm"}),
    ];
    let request = json!({"id": ac_protocol::RequestId::generate(), "session_id": s.id,
        "turn_id": tid, "liveness": "eternal", "status": "pondering", "kind": "survey",
        "survey": {"q": [1, 2]}, "created_at": "2026-11-29T22:41:07.120Z"});
    let patch: SessionPatch = serde_json::from_value(json!({
        "config": {"model": "m", "permission_mode": "yolo",
                   "options": {"x": [1, {"y": 2}], "n": 3, "b": true}},
        "capabilities": {"rewind": "time_travel", "reasoning": "telepathic", "steer": true},
        "workspace": {"mode": "container", "path": "/c", "image": "debian"}
    }))
    .unwrap();

    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone());
    let parsed: Vec<Item> = items
        .iter()
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .collect();
    assert!(!parsed[0].body.is_known());
    for it in &parsed {
        b.put_item(it.clone());
    }
    let req: Request = serde_json::from_value(request.clone()).unwrap();
    assert!(matches!(req.body, RequestBody::Unknown(_)));
    b.put_request(req.clone()).patch_session(patch.clone());
    b.append_event(EventPayload::ItemCompleted(ItemCompletedData {
        item: parsed[0].clone(),
    }));
    store.commit(b).await.unwrap();

    for (it, raw) in parsed.iter().zip(&items) {
        let back = store
            .session_item(s.id.clone(), it.id.clone())
            .await
            .unwrap();
        assert_eq!(&back, it);
        assert_eq!(&serde_json::to_value(&back).unwrap(), raw);
    }
    let back = store.request(req.id.clone()).await.unwrap().unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), request);
    let sess = store.session(s.id.clone()).await.unwrap().unwrap();
    assert_eq!(Some(&sess.config), patch.config.as_ref());
    assert_eq!(Some(&sess.capabilities), patch.capabilities.as_ref());
    assert_eq!(Some(&sess.workspace), patch.workspace.as_ref());
    let Replay::Events { events, .. } =
        store.events_after(s.id.clone(), 0, u64::MAX).await.unwrap()
    else {
        panic!("expected events")
    };
    let EventPayload::ItemCompleted(d) = &events[0].payload else {
        panic!("wrong payload")
    };
    assert_eq!(&serde_json::to_value(&d.item).unwrap(), &items[0]);
    // The unknown status is not `in_progress`, so the item counts as settled.
    assert!(matches!(parsed[0].status, ItemStatus::Unknown(_)));
    assert!(matches!(parsed[0].body, ItemBody::Unknown(_)));
}

async fn usage_rows_update_session_totals(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let usage: ac_protocol::model::Usage =
        serde_json::from_value(json!({"tokens": {"input": 10, "output": 5}})).unwrap();
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone())
        .insert_usage(usage_row(&s, Some(&t.id), 1, usage.clone()));
    let c = store.commit(b).await.unwrap();
    assert_eq!(c.session.usage.tokens.unwrap().input, Some(10));
    // A second `turn` row for the same turn replaces the first.
    let mut b = SessionBatch::new(s.id.clone());
    b.insert_usage(usage_row(&s, Some(&t.id), 1, usage));
    let c = store.commit(b).await.unwrap();
    assert_eq!(c.session.usage.tokens.unwrap().input, Some(10));
    assert_eq!(
        store
            .usage_turns(Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

async fn patches_cannot_overwrite_usage_or_cancel_recomputation(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let patch = SessionPatch {
        usage: Some(Default::default()),
        ..Default::default()
    };
    let usage = serde_json::from_value(json!({"tool_calls": 3})).unwrap();
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone())
        .patch_session(patch.clone())
        .insert_usage(usage_row(&s, Some(&t.id), 1, usage))
        .patch_session(patch.clone());
    let c = store.commit(b).await.unwrap();
    assert_eq!(c.session.usage.tool_calls, Some(3));

    let mut b = SessionBatch::new(s.id.clone());
    b.patch_session(patch);
    let c = store.commit(b).await.unwrap();
    assert_eq!(c.session.usage.tool_calls, Some(3));
    assert_eq!(
        store.session(s.id).await.unwrap().unwrap().usage,
        c.session.usage
    );
}

#[tokio::test]
async fn status_patch_reuses_totals_until_explicit_repair() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let usage = serde_json::from_value(json!({"tool_calls": 3})).unwrap();
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone())
        .insert_usage(usage_row(&s, Some(&t.id), 1, usage));
    store.commit(b).await.unwrap();

    // Simulate an out-of-band correction to distinguish a full rollup from
    // reuse of the stored total without relying on timing.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE usage_turn SET tool_calls = 4", [])
        .unwrap();
    let mut b = SessionBatch::new(s.id.clone());
    b.patch_session(SessionPatch {
        status: Some(SessionStatus::Running),
        ..Default::default()
    });
    let c = store.commit(b).await.unwrap();
    assert_eq!(c.session.status, SessionStatus::Running);
    assert_eq!(c.session.usage.tool_calls, Some(3));

    let repaired = store.recompute_session_usage(s.id.clone()).await.unwrap();
    assert_eq!(repaired.tool_calls, Some(4));
    assert_eq!(store.session(s.id).await.unwrap().unwrap().usage, repaired);
}

both!(
    commit_returns_sequenced_events,
    sequences_are_gapless_under_concurrency,
    failed_batch_leaves_nothing_behind,
    invalid_batches_are_rejected,
    session_fields_round_trip,
    unknown_variants_and_values_reload_losslessly,
    usage_rows_update_session_totals,
    patches_cannot_overwrite_usage_or_cancel_recomputation,
);
