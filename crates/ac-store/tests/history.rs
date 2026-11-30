#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::model::{
    ContentBlock, ImageBlock, Item, ItemBody, ItemStatus, RequestStatus, UserMessageItem,
};
use ac_store::{Error, ImageData, PageCursor, SessionBatch, Store, Window};
use common::*;

fn window(turns: u32, max_bytes: u64) -> Window {
    Window {
        turns,
        max_bytes,
        images: ImageData::Keep,
    }
}

fn size<T: serde::Serialize>(v: &T) -> u64 {
    serde_json::to_string(v).unwrap().len() as u64
}

fn ids(items: &[Item]) -> Vec<String> {
    items.iter().map(|i| i.id.to_string()).collect()
}

async fn snapshot_respects_turn_count(store: Store) {
    let (_, s) = setup(&store).await;
    let (turns, items) = fill(&store, &s, 5, 3, 10).await;
    let snap = store
        .snapshot(s.id.clone(), window(3, u64::MAX))
        .await
        .unwrap();
    assert_eq!(snap.turns, turns[2..].to_vec());
    assert_eq!(ids(&snap.items), ids(&items[6..]));
    assert!(snap.has_older);

    let snap = store
        .snapshot(s.id.clone(), window(10, u64::MAX))
        .await
        .unwrap();
    assert_eq!(snap.turns.len(), 5);
    assert_eq!(ids(&snap.items), ids(&items));
    assert!(!snap.has_older);
    assert_eq!(snap.last_seq, snap.session.last_seq);
}

async fn snapshot_byte_budget_makes_oldest_turn_partial(store: Store) {
    let (_, s) = setup(&store).await;
    let (turns, items) = fill(&store, &s, 3, 4, 1_000).await;
    let full = store
        .snapshot(s.id.clone(), Window::default())
        .await
        .unwrap();
    assert!(!full.has_older);
    let item = size(&items[0]);
    let turn = size(&turns[0]);
    // Room for everything except the oldest turn and the two oldest items of
    // the middle turn (with a little slack, less than one item).
    let budget = full.bytes - turn - 6 * item + 10;
    let snap = store
        .snapshot(s.id.clone(), window(50, budget))
        .await
        .unwrap();
    assert!(snap.bytes <= budget);
    assert_eq!(snap.turns, turns[1..].to_vec());
    assert_eq!(ids(&snap.items), ids(&items[6..]));
    assert!(snap.has_older);

    // Page back from the oldest item held: the rest of the middle turn, then
    // the oldest turn.
    let oldest = snap.items[0].id.clone();
    let page = store
        .items_page(
            s.id.clone(),
            PageCursor::BeforeItem(oldest),
            Window::default(),
        )
        .await
        .unwrap();
    assert_eq!(page.turns, turns[..2].to_vec());
    assert_eq!(ids(&page.items), ids(&items[..6]));
    assert!(!page.has_older);

    // The same page under a small budget is partial and says so.
    let small = store
        .items_page(
            s.id.clone(),
            PageCursor::BeforeItem(snap.items[0].id.clone()),
            window(50, turn + item + 10),
        )
        .await
        .unwrap();
    assert_eq!(ids(&small.items), ids(&items[5..6]));
    assert!(small.has_older);
    let result = small.into_result();
    assert_eq!(result.turns.len(), 1);
}

async fn huge_item_is_still_delivered(store: Store) {
    let (_, s) = setup(&store).await;
    let (_, items) = fill(&store, &s, 2, 2, 100_000).await;
    let snap = store
        .snapshot(s.id.clone(), window(50, 1_000))
        .await
        .unwrap();
    assert_eq!(ids(&snap.items), ids(&items[3..]));
    assert!(snap.bytes > 1_000);
    assert!(snap.has_older);
    let page = store
        .items_page(
            s.id.clone(),
            PageCursor::BeforeItem(items[3].id.clone()),
            window(50, 1_000),
        )
        .await
        .unwrap();
    assert_eq!(ids(&page.items), ids(&items[2..3]));
    assert!(page.has_older);
}

async fn paging_before_turn_and_turn_limit(store: Store) {
    let (_, s) = setup(&store).await;
    let (turns, items) = fill(&store, &s, 4, 2, 10).await;
    let page = store
        .items_page(
            s.id.clone(),
            PageCursor::BeforeTurn(turns[2].id.clone()),
            window(1, u64::MAX),
        )
        .await
        .unwrap();
    assert_eq!(page.turns, vec![turns[1].clone()]);
    assert_eq!(ids(&page.items), ids(&items[2..4]));
    assert!(page.has_older);

    // before_item at the first item of a turn skips straight to older turns.
    let page = store
        .items_page(
            s.id.clone(),
            PageCursor::BeforeItem(items[4].id.clone()),
            window(2, u64::MAX),
        )
        .await
        .unwrap();
    assert_eq!(page.turns, turns[..2].to_vec());
    assert!(!page.has_older);

    // Nothing older.
    let page = store
        .items_page(
            s.id.clone(),
            PageCursor::BeforeTurn(turns[0].id.clone()),
            Window::default(),
        )
        .await
        .unwrap();
    assert!(page.turns.is_empty() && page.items.is_empty() && !page.has_older);

    // Cursors from another session are not found.
    let (_, other) = setup(&store).await;
    let err = store
        .items_page(
            other.id.clone(),
            PageCursor::BeforeItem(items[0].id.clone()),
            Window::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotFound { kind: "item", .. }));
}

async fn rewound_turns_are_present_and_flagged(store: Store) {
    let (_, s) = setup(&store).await;
    let (turns, _) = fill(&store, &s, 3, 1, 10).await;
    let mut b = SessionBatch::new(s.id.clone());
    b.mark_turns_rewound(vec![turns[1].id.clone(), turns[2].id.clone()], ts(99_000));
    store.commit(b).await.unwrap();
    let snap = store
        .snapshot(s.id.clone(), Window::default())
        .await
        .unwrap();
    assert_eq!(snap.turns.len(), 3);
    assert!(snap.turns[0].rewound_at.is_none());
    assert_eq!(snap.turns[1].rewound_at, Some(ts(99_000)));
    assert_eq!(snap.turns[2].rewound_at, Some(ts(99_000)));
    assert_eq!(store.next_turn_index(s.id.clone()).await.unwrap(), 3);
    assert_eq!(store.session_turns(s.id.clone()).await.unwrap().len(), 3);
}

async fn in_progress_items_and_requests(store: Store) {
    let (_, s) = setup(&store).await;
    let (turns, items) = fill(&store, &s, 3, 1, 10).await;
    let mut running = message(&turns[2].id, "partial");
    running.status = ItemStatus::InProgress;
    running.completed_at = None;
    let open_old = permission(&s.id, &turns[0].id, RequestStatus::Open);
    let resolved_old = permission(&s.id, &turns[0].id, RequestStatus::Resolved);
    let resolved_new = permission(&s.id, &turns[2].id, RequestStatus::Resolved);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_item(running.clone())
        .put_request(open_old.clone())
        .put_request(resolved_old.clone())
        .put_request(resolved_new.clone());
    store.commit(b).await.unwrap();

    let snap = store
        .snapshot(s.id.clone(), window(1, u64::MAX))
        .await
        .unwrap();
    assert_eq!(ids(&snap.items), ids(&items[2..]));
    let req_ids: Vec<_> = snap.requests.iter().map(|r| r.id.clone()).collect();
    assert!(
        req_ids.contains(&open_old.id),
        "open requests are always included"
    );
    assert!(req_ids.contains(&resolved_new.id));
    assert!(!req_ids.contains(&resolved_old.id));
    assert_eq!(
        store.in_progress_items(s.id.clone()).await.unwrap(),
        vec![running.clone()]
    );
    assert_eq!(
        store.open_requests(s.id.clone()).await.unwrap(),
        vec![open_old]
    );

    // An item the actor holds in flight is never in both lists.
    let mut stale = items[2].clone();
    stale.status = ItemStatus::InProgress;
    let full = snap.into_snapshot(vec![stale.clone(), running]);
    assert!(!full.items.iter().any(|i| i.id == stale.id));
    assert_eq!(full.in_flight.len(), 2);
    assert_eq!(
        store.turn_items(turns[2].id.clone()).await.unwrap().len(),
        2
    );
}

async fn image_data_can_be_omitted(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let mut it = message(&t.id, "");
    it.body = ItemBody::UserMessage(UserMessageItem {
        content: vec![ContentBlock::Image(ImageBlock {
            media_type: "image/png".into(),
            data: Some("A".repeat(50_000)),
            size: Some(37_500),
        })],
    });
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t).put_item(it.clone());
    store.commit(b).await.unwrap();

    let keep = store
        .snapshot(s.id.clone(), Window::default())
        .await
        .unwrap();
    let omit = store
        .snapshot(
            s.id.clone(),
            Window {
                images: ImageData::Omit,
                ..Window::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(keep.items[0], it);
    let ItemBody::UserMessage(m) = &omit.items[0].body else {
        panic!("wrong kind")
    };
    let ContentBlock::Image(img) = &m.content[0] else {
        panic!("wrong block")
    };
    assert!(img.data.is_none() && img.size == Some(37_500));
    assert!(omit.bytes + 40_000 < keep.bytes);
    assert_eq!(
        store
            .session_item(s.id.clone(), it.id.clone())
            .await
            .unwrap(),
        it
    );
}

both!(
    snapshot_respects_turn_count,
    snapshot_byte_budget_makes_oldest_turn_partial,
    huge_item_is_still_delivered,
    paging_before_turn_and_turn_limit,
    rewound_turns_are_present_and_flagged,
    in_progress_items_and_requests,
    image_data_can_be_omitted,
);
