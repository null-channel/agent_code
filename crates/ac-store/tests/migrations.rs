#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_store::{Error, SCHEMA_VERSION, Store};

#[tokio::test]
async fn fresh_database_migrates_and_reopen_is_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/dir/agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let (p, s) = common::setup(&store).await;
    drop(store);

    // Reopen: migrations are already applied; data is intact.
    let store = Store::open(&path).await.unwrap();
    assert_eq!(store.session(s.id.clone()).await.unwrap().unwrap().id, s.id);
    assert_eq!(store.project(p.id.clone()).await.unwrap().unwrap(), p);
    drop(store);

    let conn = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, SCHEMA_VERSION);
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    for table in ac_store::schema::TABLES {
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "table {table} missing");
    }
}

#[tokio::test]
async fn newer_schema_is_refused_without_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    drop(Store::open(&path).await.unwrap());
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let err = Store::open(&path).await.unwrap_err();
    match err {
        Error::SchemaTooNew { found, supported } => {
            assert_eq!(found, SCHEMA_VERSION + 1);
            assert_eq!(supported, SCHEMA_VERSION);
        }
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
    let conn = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, SCHEMA_VERSION + 1);
}

#[tokio::test]
async fn in_memory_store_migrates_and_is_private() {
    let a = Store::open_in_memory().await.unwrap();
    let b = Store::open_in_memory().await.unwrap();
    common::setup(&a).await;
    assert_eq!(a.projects().await.unwrap().len(), 1);
    assert!(b.projects().await.unwrap().is_empty());
}

#[tokio::test]
async fn store_handles_can_be_used_from_a_current_thread_runtime() {
    let store = Store::open_in_memory().await.unwrap();
    let clone = store.clone();
    let (_, s) = common::setup(&clone).await;
    assert!(store.session(s.id).await.unwrap().is_some());
}

#[tokio::test]
async fn bad_data_on_disk_is_a_typed_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let (_, s) = common::setup(&store).await;
    let (turns, items) = common::fill(&store, &s, 1, 1, 10).await;
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE item SET data = '{not json' WHERE id = ?1",
            [items[0].id.as_str()],
        )
        .unwrap();
        conn.execute(
            "UPDATE session SET workspace = '42' WHERE id = ?1",
            [s.id.as_str()],
        )
        .unwrap();
        conn.execute(
            "UPDATE turn SET data = '{}' WHERE id = ?1",
            [turns[0].id.as_str()],
        )
        .unwrap();
    }
    let err = store
        .session_item(s.id.clone(), items[0].id.clone())
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::Corrupt { table: "item", .. }),
        "{err:?}"
    );
    let err = store.session(s.id.clone()).await.unwrap_err();
    assert!(
        matches!(
            err,
            Error::Corrupt {
                table: "session",
                ..
            }
        ),
        "{err:?}"
    );
    let err = store.turn(turns[0].id.clone()).await.unwrap_err();
    assert!(
        matches!(err, Error::Corrupt { table: "turn", .. }),
        "{err:?}"
    );
    // The store keeps working.
    assert_eq!(store.projects().await.unwrap().len(), 1);
}

#[tokio::test]
async fn reads_are_not_blocked_by_a_queued_write_backlog() {
    // Many writes queued at once; reads interleave and always see a
    // consistent, committed `last_seq` that never goes backwards.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("agentcode.db")).await.unwrap();
    let (_, s) = common::setup(&store).await;
    let writer = {
        let store = store.clone();
        let sid = s.id.clone();
        tokio::spawn(async move {
            for _ in 0..200 {
                let mut b = ac_store::SessionBatch::new(sid.clone());
                b.append_event(ac_protocol::events::EventPayload::SessionUpdated(
                    Default::default(),
                ));
                store.commit(b).await.unwrap();
            }
        })
    };
    let mut prev = 0;
    while !writer.is_finished() {
        let snap = store
            .snapshot(s.id.clone(), ac_store::Window::default())
            .await
            .unwrap();
        assert!(snap.last_seq >= prev);
        assert_eq!(snap.last_seq, snap.session.last_seq);
        prev = snap.last_seq;
    }
    writer.await.unwrap();
}
