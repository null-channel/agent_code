//! Event replay and pruning, session listing, project rules and deletion.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::events::EventPayload;
use ac_protocol::methods::session::SessionListParams;
use ac_protocol::model::{RequestStatus, SessionPatch, SessionStatus};
use ac_store::settings::USAGE_KEEP_AFTER_DELETE;
use ac_store::{Error, EventRetention, Replay, SessionBatch, Store};
use common::*;

async fn append(store: &Store, s: &ac_protocol::model::Session, n: usize, at_ms: i64) {
    for _ in 0..n {
        let mut b = SessionBatch::new(s.id.clone());
        b.append_event_at(
            ts(at_ms),
            EventPayload::SessionUpdated(SessionPatch::default()),
        );
        store.commit(b).await.unwrap();
    }
}

async fn replay_and_pruning(store: Store) {
    let (_, s) = setup(&store).await;
    append(&store, &s, 5, 1_000).await;
    append(&store, &s, 5, 9_000).await;

    let Replay::Events {
        events,
        last_seq,
        bytes,
    } = store.events_after(s.id.clone(), 7, u64::MAX).await.unwrap()
    else {
        panic!("expected events")
    };
    assert_eq!(last_seq, 10);
    assert!(bytes > 0);
    assert_eq!(
        events.iter().map(|e| e.seq.unwrap()).collect::<Vec<_>>(),
        vec![8, 9, 10]
    );
    let up_to_date = store
        .events_after(s.id.clone(), 10, u64::MAX)
        .await
        .unwrap();
    assert!(matches!(up_to_date, Replay::Events { ref events, .. } if events.is_empty()));
    assert_eq!(
        store
            .events_after(s.id.clone(), 11, u64::MAX)
            .await
            .unwrap(),
        Replay::Ahead { last_seq: 10 }
    );
    assert_eq!(
        store.events_after(s.id.clone(), 0, 10).await.unwrap(),
        Replay::TooLarge { last_seq: 10 }
    );

    // Prune events before t=5000 but keep the newest 7: seqs 1..=3 go.
    let n = store
        .prune_events(EventRetention {
            before: ts(5_000),
            keep_latest: 7,
        })
        .await
        .unwrap();
    assert_eq!(n, 3);
    assert_eq!(
        store.events_after(s.id.clone(), 2, u64::MAX).await.unwrap(),
        Replay::Pruned { last_seq: 10 }
    );
    let r = store.events_after(s.id.clone(), 3, u64::MAX).await.unwrap();
    assert!(matches!(r, Replay::Events { ref events, .. } if events.len() == 7));

    // Pruning everything old still reports pruned, and new events continue.
    store
        .prune_events(EventRetention {
            before: ts(100_000),
            keep_latest: 0,
        })
        .await
        .unwrap();
    assert!(matches!(
        store.events_after(s.id.clone(), 9, u64::MAX).await.unwrap(),
        Replay::Pruned { .. }
    ));
    append(&store, &s, 1, 200_000).await;
    let r = store
        .events_after(s.id.clone(), 10, u64::MAX)
        .await
        .unwrap();
    assert!(
        matches!(r, Replay::Events { ref events, last_seq: 11, .. } if events[0].seq == Some(11))
    );
    let err = store
        .events_after(session(&s.project_id).id, 0, u64::MAX)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        Error::NotFound {
            kind: "session",
            ..
        }
    ));
}

async fn listing_filters_and_pages(store: Store) {
    let p1 = project();
    let p2 = project();
    store.insert_project(p1.clone()).await.unwrap();
    store.insert_project(p2.clone()).await.unwrap();
    let mut all = Vec::new();
    for i in 0..7 {
        let mut s = session(if i % 2 == 0 { &p1.id } else { &p2.id });
        s.updated_at = ts(1_000 + i);
        s.archived = i == 6;
        s.status = if i < 3 {
            SessionStatus::Running
        } else {
            SessionStatus::Idle
        };
        store.commit(SessionBatch::create(s.clone())).await.unwrap();
        all.push(s);
    }
    // Newest first, archived left out, paged by 2.
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = store
            .list_sessions(SessionListParams {
                cursor: cursor.clone(),
                limit: Some(2),
                project_id: None,
                status: None,
                include_archived: false,
            })
            .await
            .unwrap();
        assert!(page.items.len() <= 2);
        seen.extend(page.items.into_iter().map(|s| s.id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    let expected: Vec<_> = all[..6].iter().rev().map(|s| s.id.clone()).collect();
    assert_eq!(seen, expected);

    let page = store
        .list_sessions(SessionListParams {
            cursor: None,
            limit: None,
            project_id: Some(p1.id.clone()),
            status: Some(vec![SessionStatus::Running]),
            include_archived: true,
        })
        .await
        .unwrap();
    let got: Vec<_> = page.items.iter().map(|s| s.id.clone()).collect();
    assert_eq!(got, vec![all[2].id.clone(), all[0].id.clone()]);

    let archived = store
        .list_sessions(SessionListParams {
            cursor: None,
            limit: None,
            project_id: None,
            status: None,
            include_archived: true,
        })
        .await
        .unwrap();
    assert_eq!(archived.items.len(), 7);
    let bad = store
        .list_sessions(SessionListParams {
            cursor: Some("nonsense".into()),
            limit: None,
            project_id: None,
            status: None,
            include_archived: false,
        })
        .await;
    assert!(matches!(bad, Err(Error::InvalidCursor(_))));
}

async fn projects(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    let mut dup = project();
    dup.root = p.root.clone();
    assert!(matches!(
        store.insert_project(dup).await,
        Err(Error::Conflict(_))
    ));
    assert_eq!(
        store.project_by_root(p.root.clone()).await.unwrap(),
        Some(p.clone())
    );
    let mut renamed = p.clone();
    renamed.name = "renamed".into();
    store.update_project(renamed.clone()).await.unwrap();
    assert_eq!(store.projects().await.unwrap(), vec![renamed.clone()]);

    let s = session(&p.id);
    store.commit(SessionBatch::create(s.clone())).await.unwrap();
    assert!(matches!(
        store.remove_project(p.id.clone()).await,
        Err(Error::ProjectInUse(_))
    ));
    store.delete_session(s.id).await.unwrap();
    assert_eq!(
        store.remove_project(p.id.clone()).await.unwrap(),
        Some(renamed)
    );
    assert_eq!(store.remove_project(p.id).await.unwrap(), None);
}

async fn delete_cascades(store: Store, keep_usage: bool) {
    if keep_usage {
        store
            .set_setting(USAGE_KEEP_AFTER_DELETE, true)
            .await
            .unwrap();
    }
    let (_, s) = setup(&store).await;
    let (_, keep) = setup(&store).await;
    for target in [&s, &keep] {
        let (turns, _) = fill(&store, target, 2, 2, 10).await;
        let mut b = SessionBatch::new(target.id.clone());
        b.put_request(permission(&target.id, &turns[0].id, RequestStatus::Open))
            .insert_usage(usage_row(target, Some(&turns[0].id), 1, Default::default()))
            .append_event(EventPayload::SessionUpdated(SessionPatch::default()));
        store.commit(b).await.unwrap();
    }
    let turns = store.session_turns(s.id.clone()).await.unwrap();
    let items = store.turn_items(turns[0].id.clone()).await.unwrap();

    let summary = store.delete_session(s.id.clone()).await.unwrap().unwrap();
    assert_eq!(summary.id, s.id);
    assert!(store.delete_session(s.id.clone()).await.unwrap().is_none());
    assert!(store.session(s.id.clone()).await.unwrap().is_none());
    assert!(store.turn(turns[0].id.clone()).await.unwrap().is_none());
    assert!(
        store
            .turn_items(turns[0].id.clone())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        store.session_item(s.id.clone(), items[0].id.clone()).await,
        Err(Error::NotFound { .. })
    ));
    assert!(store.open_requests(s.id.clone()).await.unwrap().is_empty());
    assert!(matches!(
        store.events_after(s.id.clone(), 0, u64::MAX).await,
        Err(Error::NotFound { .. })
    ));
    let rows = store.usage_turns(Default::default()).await.unwrap().items;
    let deleted_rows = rows.iter().filter(|r| r.session_id == s.id).count();
    assert_eq!(deleted_rows, usize::from(keep_usage));
    // The other session is untouched.
    assert_eq!(store.session_turns(keep.id.clone()).await.unwrap().len(), 2);
    assert_eq!(store.open_requests(keep.id.clone()).await.unwrap().len(), 1);
    assert!(rows.iter().any(|r| r.session_id == keep.id));
}

async fn delete_cascades_dropping_usage(store: Store) {
    delete_cascades(store, false).await;
}

async fn delete_cascades_keeping_usage(store: Store) {
    delete_cascades(store, true).await;
}

both!(
    replay_and_pruning,
    listing_filters_and_pages,
    projects,
    delete_cascades_dropping_usage,
    delete_cascades_keeping_usage,
);
