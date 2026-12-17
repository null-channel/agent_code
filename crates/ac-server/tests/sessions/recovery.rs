//! Start-up repair: in-progress items left in sessions that were not in a
//! turn, and no repeated repair of a session kept waiting on a resumable
//! request.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::common::wrap::Wrap;
use crate::common::*;
use ac_protocol::model::{
    AgentMessageItem, Item, ItemBody, ItemStatus, SessionPatch, SessionStatus,
};
use ac_protocol::{ItemId, SessionId, Timestamp};
use ac_server::config::AgentDefinition;
use ac_server::testing::TestServer;
use ac_store::{SessionBatch, Store};

async fn server(path: &std::path::Path, wrap: &Arc<Wrap>) -> TestServer {
    let store = Store::open(path).await.unwrap();
    TestServer::builder()
        .store(store)
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .start()
        .await
        .unwrap()
}

async fn last_seq(store: &Store, sid: &SessionId) -> u64 {
    store.session(sid.clone()).await.unwrap().unwrap().last_seq
}

/// Leaves an item in progress in the session's last turn, as when the
/// process died after the turn ended while the driver was still sending
/// items. `status` is stored for the session too.
async fn leave_item(store: &Store, sid: &SessionId, status: SessionStatus) -> ItemId {
    let turns = store.session_turns(sid.clone()).await.unwrap();
    let item = Item {
        id: ItemId::generate(),
        turn_id: turns.last().unwrap().id.clone(),
        parent_id: None,
        status: ItemStatus::InProgress,
        created_at: Timestamp::now(),
        completed_at: None,
        body: ItemBody::AgentMessage(AgentMessageItem {
            text: "late".into(),
        }),
    };
    let mut b = SessionBatch::new(sid.clone());
    b.put_item(item.clone());
    let error = (status == SessionStatus::Error).then(|| "the harness died".to_owned());
    b.patch_session(SessionPatch {
        status: Some(status),
        error,
        ..SessionPatch::default()
    });
    store.commit(b).await.unwrap();
    item.id
}

async fn item_status(store: &Store, sid: &SessionId, id: &ItemId) -> ItemStatus {
    store
        .session_item(sid.clone(), id.clone())
        .await
        .unwrap()
        .status
}

#[tokio::test(start_paused = true)]
async fn items_left_in_progress_in_idle_and_error_sessions_are_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let wrap = Wrap::new("wrap");
    let ts = server(&path, &wrap).await;
    let mut c = ts.client().await.unwrap();
    let idle = create(&ts, &mut c, "w").await;
    let failed = create(&ts, &mut c, "w").await;
    for s in [&idle, &failed] {
        subscribe(&mut c, &s.id, None).await;
        run_turn(&mut c, &s.id, "hello").await;
    }
    ts.server.shutdown().await;
    drop(c);
    let store = ts.server.store().clone();
    drop(ts);
    let a = leave_item(&store, &idle.id, SessionStatus::Idle).await;
    let b = leave_item(&store, &failed.id, SessionStatus::Error).await;
    let seq_idle = last_seq(&store, &idle.id).await;
    let seq_failed = last_seq(&store, &failed.id).await;

    let ts = server(&path, &wrap).await;
    let store = ts.server.store().clone();
    assert_eq!(
        item_status(&store, &idle.id, &a).await,
        ItemStatus::Cancelled
    );
    assert_eq!(
        item_status(&store, &failed.id, &b).await,
        ItemStatus::Cancelled
    );
    // One `item.completed` each; the stored status is kept.
    assert_eq!(last_seq(&store, &idle.id).await, seq_idle + 1);
    assert_eq!(last_seq(&store, &failed.id).await, seq_failed + 1);
    let s = store.session(failed.id.clone()).await.unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Error);
    assert_eq!(s.error.as_deref(), Some("the harness died"));
    let s = store.session(idle.id.clone()).await.unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Idle);
    let mut c = ts.client().await.unwrap();
    let mut events = Vec::new();
    if let ac_protocol::sync::SessionSubscribeResult::Replay(r) =
        subscribe(&mut c, &idle.id, Some(seq_idle)).await
    {
        events = r.events;
    }
    assert_eq!(types(&events), vec!["item.completed"]);

    // Nothing left to repair: another restart adds no event.
    drop(c);
    drop(ts);
    let ts = server(&path, &wrap).await;
    let store = ts.server.store().clone();
    assert_eq!(last_seq(&store, &idle.id).await, seq_idle + 1);
    assert_eq!(last_seq(&store, &failed.id).await, seq_failed + 1);
}

#[tokio::test(start_paused = true)]
async fn a_session_waiting_on_a_resumable_request_is_repaired_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let wrap = Wrap::new("wrap");
    wrap.hooks.resumable.store(true, Ordering::SeqCst);
    let ts = server(&path, &wrap).await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: permission").await;
    c.until("request.opened").await.unwrap();

    // The first restart fails the turn and keeps the request.
    let ts2 = server(&path, &wrap).await;
    let store = ts2.server.store().clone();
    let got = store.session(s.id.clone()).await.unwrap().unwrap();
    assert_eq!(got.status, SessionStatus::Waiting);
    let after_first = got.last_seq;
    drop(ts2);
    // Later restarts find nothing to repair.
    for _ in 0..2 {
        let ts3 = server(&path, &wrap).await;
        assert_eq!(last_seq(ts3.server.store(), &s.id).await, after_first);
        drop(ts3);
    }
}

#[tokio::test(start_paused = true)]
async fn background_repair_serves_at_once_and_holds_back_sessions_it_may_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let mut all = Vec::new();
    for _ in 0..40 {
        all.push(create(&ts, &mut c, "mock").await);
    }
    let broken = all[17].clone();
    subscribe(&mut c, &broken.id, None).await;
    run_turn(&mut c, &broken.id, "hello").await;
    ts.server.shutdown().await;
    drop(c);
    let store = ts.server.store().clone();
    drop(ts);
    let item = leave_item(&store, &broken.id, SessionStatus::Running).await;
    drop(store);

    let store = Store::open(&path).await.unwrap();
    let ts = TestServer::builder()
        .store(store)
        .background_repair()
        .start()
        .await
        .unwrap();
    // Connections work while repair runs; the broken session is answered
    // only once repaired, never in its stale state and never with an error.
    let mut c = ts.client().await.unwrap();
    let got = c
        .request("session/get", serde_json::json!({"session_id": broken.id}))
        .await
        .unwrap();
    assert_eq!(got["session"]["status"], "idle", "{got}");
    let r = subscribe(&mut c, &broken.id, None).await;
    let ac_protocol::sync::SessionSubscribeResult::Snapshot(snap) = r else {
        panic!("expected a snapshot")
    };
    let cancelled = snap
        .items
        .iter()
        .find(|i| i.id == item)
        .map(|i| i.status.clone());
    assert_eq!(cancelled, Some(ItemStatus::Cancelled));
    // Every other session works too.
    for s in &all {
        let got = c
            .request("session/get", serde_json::json!({"session_id": s.id}))
            .await
            .unwrap();
        assert_eq!(got["session"]["status"], "idle");
    }
    ts.server.wait_repaired().await;
    let store = ts.server.store().clone();
    assert_eq!(
        item_status(&store, &broken.id, &item).await,
        ItemStatus::Cancelled
    );
}
