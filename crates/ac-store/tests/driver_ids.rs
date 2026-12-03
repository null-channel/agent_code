//! Driver-local ids of turns and requests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::model::RequestStatus;
use ac_protocol::{RequestId, SessionId, TurnId};
use ac_store::{DriverIds, Error, SessionBatch, Store};
use common::*;

async fn driver_ids_round_trip(store: Store) {
    let (_, s) = setup(&store).await;
    let t0 = turn(&s.id, 0);
    let t1 = turn(&s.id, 1);
    let r0 = permission(&s.id, &t0.id, RequestStatus::Open);
    let r1 = permission(&s.id, &t1.id, RequestStatus::Open);

    // Nothing set yet: both maps are empty.
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t0.clone())
        .put_turn(t1.clone())
        .put_request(r0.clone())
        .put_request(r1.clone());
    store.commit(b).await.unwrap();
    assert_eq!(
        store.driver_ids(s.id.clone()).await.unwrap(),
        DriverIds::default()
    );

    // Set in the same batch as the put, and in a later batch.
    let t2 = turn(&s.id, 2);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t2.clone())
        .set_driver_turn_id(t2.id.clone(), Some("drv-turn-2".into()))
        .set_driver_turn_id(t0.id.clone(), Some("drv-turn-0".into()))
        .set_driver_request_id(r0.id.clone(), Some("drv-req-0".into()));
    store.commit(b).await.unwrap();
    let ids = store.driver_ids(s.id.clone()).await.unwrap();
    assert_eq!(ids.turns.len(), 2);
    assert_eq!(
        ids.turns.get(&t0.id).map(String::as_str),
        Some("drv-turn-0")
    );
    assert_eq!(
        ids.turns.get(&t2.id).map(String::as_str),
        Some("drv-turn-2")
    );
    assert_eq!(ids.turns.get(&t1.id), None, "a turn without one is absent");
    assert_eq!(ids.requests.len(), 1);
    assert_eq!(
        ids.requests.get(&r0.id).map(String::as_str),
        Some("drv-req-0")
    );
    assert_eq!(ids.requests.get(&r1.id), None);

    // Replacing the turn or request keeps the driver id; rewinding too.
    let mut t0b = t0.clone();
    t0b.model = Some("m2".into());
    let mut r0b = r0.clone();
    r0b.status = RequestStatus::Resolved;
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t0b)
        .put_request(r0b)
        .mark_turns_rewound(vec![t0.id.clone()], ts(99_000));
    store.commit(b).await.unwrap();
    let ids2 = store.driver_ids(s.id.clone()).await.unwrap();
    assert_eq!(ids2, ids);

    // Overwrite and clear.
    let mut b = SessionBatch::new(s.id.clone());
    b.set_driver_turn_id(t0.id.clone(), Some("drv-turn-0b".into()))
        .set_driver_turn_id(t2.id.clone(), None)
        .set_driver_request_id(r0.id.clone(), None);
    store.commit(b).await.unwrap();
    let ids = store.driver_ids(s.id.clone()).await.unwrap();
    assert_eq!(ids.turns.len(), 1);
    assert_eq!(
        ids.turns.get(&t0.id).map(String::as_str),
        Some("drv-turn-0b")
    );
    assert!(ids.requests.is_empty());

    // Another session's ids are separate.
    let (_, other) = setup(&store).await;
    assert_eq!(
        store.driver_ids(other.id.clone()).await.unwrap(),
        DriverIds::default()
    );
}

async fn driver_ids_are_checked_and_atomic(store: Store) {
    let (_, s) = setup(&store).await;
    let (_, other) = setup(&store).await;
    let t = turn(&s.id, 0);
    let r = permission(&s.id, &t.id, RequestStatus::Open);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone()).put_request(r.clone());
    store.commit(b).await.unwrap();

    // Unknown turn or request.
    let mut b = SessionBatch::new(s.id.clone());
    b.set_driver_turn_id(TurnId::generate(), Some("x".into()));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::NotFound { kind: "turn", .. }
    ));
    let mut b = SessionBatch::new(s.id.clone());
    b.set_driver_request_id(RequestId::generate(), Some("x".into()));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::NotFound {
            kind: "request",
            ..
        }
    ));

    // Through another session's batch.
    let mut b = SessionBatch::new(other.id.clone());
    b.set_driver_turn_id(t.id.clone(), Some("x".into()));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::WrongSession { kind: "turn", .. }
    ));
    let mut b = SessionBatch::new(other.id.clone());
    b.set_driver_request_id(r.id.clone(), Some("x".into()));
    assert!(matches!(
        store.commit(b).await.unwrap_err(),
        Error::WrongSession {
            kind: "request",
            ..
        }
    ));

    // A failing batch sets nothing.
    let mut b = SessionBatch::new(s.id.clone());
    b.set_driver_turn_id(t.id.clone(), Some("drv".into()))
        .set_driver_request_id(RequestId::generate(), Some("x".into()));
    assert!(store.commit(b).await.is_err());
    assert_eq!(
        store.driver_ids(s.id.clone()).await.unwrap(),
        DriverIds::default()
    );

    // Unknown session.
    assert!(matches!(
        store.driver_ids(SessionId::generate()).await.unwrap_err(),
        Error::NotFound {
            kind: "session",
            ..
        }
    ));
}

both!(driver_ids_round_trip, driver_ids_are_checked_and_atomic);

/// Driver ids survive closing and reopening the database.
#[tokio::test]
async fn driver_ids_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let r = permission(&s.id, &t.id, RequestStatus::Open);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t.clone())
        .put_request(r.clone())
        .set_driver_turn_id(t.id.clone(), Some("thread-1/turn-1".into()))
        .set_driver_request_id(r.id.clone(), Some("42".into()));
    store.commit(b).await.unwrap();
    drop(store);

    let store = Store::open(&path).await.unwrap();
    let ids = store.driver_ids(s.id.clone()).await.unwrap();
    assert_eq!(
        ids.turns.get(&t.id).map(String::as_str),
        Some("thread-1/turn-1")
    );
    assert_eq!(ids.requests.get(&r.id).map(String::as_str), Some("42"));
}
