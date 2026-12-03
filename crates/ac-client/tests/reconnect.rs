//! Reconnects, resubscribes, replay and snapshot paths, idempotent retry,
//! `sync.lost`, gaps and the server feed, against a scripted fake server
//! under a paused clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_client::memory::MemoryTransport;
use ac_client::{
    Applied, CallError, Client, MirroredSession, ServerFeedUpdate, SessionUpdate, SubscribeOptions,
    SyncState,
};
use ac_protocol::methods::{TurnStart, TurnStartParams};
use ac_protocol::model::ItemBody;
use ac_protocol::{ErrorCode, ErrorObject, ItemId, SessionId};
use common::*;
use serde_json::{Value, json};
use tokio::sync::mpsc;

async fn connected() -> (Client, ServerConn, mpsc::UnboundedReceiver<MemoryTransport>) {
    let (c, mut conns) = connector();
    let (client, server) = tokio::join!(Client::connect(config(), c), async {
        let mut s = accept(&mut conns).await;
        s.handshake().await;
        s
    });
    (client.unwrap(), server, conns)
}

async fn mirrored(
    client: &Client,
    server: &mut ServerConn,
    sid: &SessionId,
    snapshot: Value,
) -> MirroredSession {
    let (sub, params) = tokio::join!(
        client.subscribe_mirrored(sid.clone(), SubscribeOptions::default()),
        server.answer_subscribe(snapshot)
    );
    assert_eq!(params.get("after_seq"), None);
    let mut sub = sub.unwrap();
    let (update, applied) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    assert_eq!(applied, Applied::Changed);
    sub
}

fn text(sub: &MirroredSession, id: &str) -> String {
    match &sub.mirror().item(&ItemId::parse(id).unwrap()).unwrap().body {
        ItemBody::AgentMessage(m) => m.text.clone(),
        other => panic!("{other:?}"),
    }
}

/// Reads updates until the mirror's cursor reaches `seq`.
async fn until_seq(sub: &mut MirroredSession, seq: u64) {
    while sub.mirror().last_seq() != Some(seq) {
        sub.next().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_mid_stream_replays_from_the_last_seq() {
    let (client, mut server, mut conns) = connected().await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    server.event(&ev(
        &sid,
        Some(1),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    ));
    server.event(&ev(
        &sid,
        Some(2),
        "item.started",
        json!({"item": message("itm_1", "trn_1", "", "in_progress", 1)}),
    ));
    server.event(&ev(
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_1", "channel": "text", "text": "Hel"}),
    ));
    until_seq(&mut sub, 2).await;
    sub.next().await.unwrap();
    assert_eq!(text(&sub, "itm_1"), "Hel");
    // The connection drops mid-message; the server streamed more meanwhile.
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let missed = ev(
        &sid,
        Some(3),
        "request.opened",
        json!({"request": permission("req_1", &sid, "trn_1", "open")}),
    );
    let in_flight = message("itm_1", "trn_1", "Hello, wor", "in_progress", 1);
    let params = server
        .answer_subscribe(replay(&[missed], &[in_flight], 3))
        .await;
    assert_eq!(params["after_seq"], 2);
    server.event(&ev(
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_1", "channel": "text", "text": "ld"}),
    ));
    server.event(&ev(
        &sid,
        Some(4),
        "item.completed",
        json!({"item": message("itm_1", "trn_1", "Hello, world", "completed", 1)}),
    ));
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    assert_eq!(text(&sub, "itm_1"), "Hello, wor");
    assert_eq!(sub.mirror().open_requests().count(), 1);
    sub.next().await.unwrap();
    assert_eq!(text(&sub, "itm_1"), "Hello, world");
    until_seq(&mut sub, 4).await;
    assert_eq!(sub.mirror().in_progress().count(), 0);
    assert_eq!(sub.mirror().sync_state(), &SyncState::Synced);
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_may_get_a_snapshot_instead() {
    let (client, mut server, mut conns) = connected().await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    server.event(&ev(
        &sid,
        Some(1),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    ));
    until_seq(&mut sub, 1).await;
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    // The log was trimmed: the server answers with a snapshot.
    let mut session = session_json(&sid);
    session["status"] = json!("idle");
    let snap = json!({
        "mode": "snapshot", "session": session,
        "turns": [turn(&sid, "trn_1", 0, "completed"), turn(&sid, "trn_2", 1, "running")],
        "items": [message("itm_1", "trn_1", "done", "completed", 1)],
        "requests": [], "in_flight": [message("itm_2", "trn_2", "go", "in_progress", 2)],
        "last_seq": 40, "has_older": false,
    });
    let params = server.answer_subscribe(snap).await;
    assert_eq!(params["after_seq"], 1);
    sub.next().await.unwrap();
    let m = sub.mirror();
    assert_eq!(m.last_seq(), Some(40));
    assert_eq!(m.turns().len(), 2);
    assert_eq!(m.running_turn().unwrap().id.as_str(), "trn_2");
    assert_eq!(text(&sub, "itm_2"), "go");
    // Live events continue from the snapshot's seq.
    server.event(&ev(
        &sid,
        Some(41),
        "item.completed",
        json!({"item": message("itm_2", "trn_2", "gone", "completed", 2)}),
    ));
    until_seq(&mut sub, 41).await;
    assert_eq!(text(&sub, "itm_2"), "gone");
}

#[tokio::test(start_paused = true)]
async fn an_in_flight_mutation_is_retried_with_the_same_key() {
    let (client, mut server, mut conns) = connected().await;
    let sid = sid();
    let params: TurnStartParams = serde_json::from_value(
        json!({"session_id": sid, "input": [{"type": "text", "text": "go"}]}),
    )
    .unwrap();
    let (result, ()) = tokio::join!(client.call::<TurnStart>(params), async {
        let first = server.expect("turn/start").await;
        // The connection drops before the response.
        server.drop_connection();
        let mut server = accept(&mut conns).await;
        server.handshake().await;
        let again = server.expect("turn/start").await;
        assert_eq!(again.params, first.params);
        let key = again.params.as_ref().unwrap()["idempotency_key"].clone();
        assert!(key.is_string());
        server.respond(&again.id, json!({"turn_id": "trn_7"}));
    });
    assert_eq!(result.unwrap().turn_id.as_str(), "trn_7");
}

#[tokio::test(start_paused = true)]
async fn sync_lost_resubscribes_on_the_same_connection() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    server.event(&ev(
        &sid,
        Some(1),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    ));
    server.event(&ev(
        &sid,
        None,
        "sync.lost",
        json!({"reason": "queue full"}),
    ));
    until_seq(&mut sub, 1).await;
    let (_, applied) = sub.next().await.unwrap();
    assert_eq!(applied, Applied::NeedsResync);
    assert_eq!(sub.mirror().sync_state(), &SyncState::Lost);
    let req = server.expect("session/subscribe").await;
    assert_eq!(req.params.as_ref().unwrap()["after_seq"], 1);
    // Events sent before the response: covered by it, except durable ones
    // past its last_seq.
    server.event(&ev(
        &sid,
        Some(2),
        "item.started",
        json!({"item": message("itm_1", "trn_1", "", "in_progress", 1)}),
    ));
    server.event(&ev(
        &sid,
        None,
        "item.delta",
        json!({"item_id": "itm_1", "channel": "text", "text": "stale"}),
    ));
    server.event(&ev(
        &sid,
        Some(3),
        "request.opened",
        json!({"request": permission("req_1", &sid, "trn_1", "open")}),
    ));
    let events = [ev(
        &sid,
        Some(2),
        "item.started",
        json!({"item": message("itm_1", "trn_1", "", "in_progress", 1)}),
    )];
    let in_flight = [message("itm_1", "trn_1", "fresh", "in_progress", 1)];
    server.respond(&req.id, replay(&events, &in_flight, 2));
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    let (update, _) = sub.next().await.unwrap();
    match update {
        SessionUpdate::Event(e) => assert_eq!(e.seq, Some(3)),
        other => panic!("{other:?}"),
    }
    assert_eq!(text(&sub, "itm_1"), "fresh");
    assert_eq!(sub.mirror().sync_state(), &SyncState::Synced);
    assert_eq!(sub.mirror().last_seq(), Some(3));
}

#[tokio::test(start_paused = true)]
async fn a_gap_resubscribes_and_duplicates_are_dropped() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 5)).await;
    server.event(&ev(
        &sid,
        Some(5),
        "turn.started",
        json!({"turn": turn(&sid, "trn_0", 0, "running")}),
    ));
    server.event(&ev(
        &sid,
        Some(6),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 1, "running")}),
    ));
    server.event(&ev(
        &sid,
        Some(9),
        "turn.completed",
        json!({"turn": turn(&sid, "trn_1", 1, "completed")}),
    ));
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Event(ref e) if e.seq == Some(6)));
    let req = server.expect("session/subscribe").await;
    assert_eq!(req.params.as_ref().unwrap()["after_seq"], 6);
    let events = [
        ev(
            &sid,
            Some(7),
            "item.started",
            json!({"item": message("itm_1", "trn_1", "x", "completed", 1)}),
        ),
        ev(
            &sid,
            Some(8),
            "item.completed",
            json!({"item": message("itm_1", "trn_1", "x", "completed", 1)}),
        ),
        ev(
            &sid,
            Some(9),
            "turn.completed",
            json!({"turn": turn(&sid, "trn_1", 1, "completed")}),
        ),
    ];
    server.respond(&req.id, replay(&events, &[], 9));
    sub.next().await.unwrap();
    assert_eq!(sub.mirror().last_seq(), Some(9));
    assert!(sub.mirror().running_turn().is_none());
    assert_eq!(sub.mirror().turns().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_unknown_subscribe_mode_resubscribes_without_after_seq() {
    let (client, mut server, mut conns) = connected().await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 3)).await;
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let p = server
        .answer_subscribe(json!({"mode": "delta", "last_seq": 3}))
        .await;
    assert_eq!(p["after_seq"], 3);
    let p = server.answer_subscribe(empty_snapshot(&sid, 3)).await;
    assert_eq!(p.get("after_seq"), None);
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
}

#[tokio::test(start_paused = true)]
async fn a_failed_resubscribe_ends_the_subscription() {
    let (client, mut server, mut conns) = connected().await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let req = server.expect("session/subscribe").await;
    server.respond_err(&req.id, ErrorObject::not_found(sid.as_str()));
    let (update, _) = sub.next().await.unwrap();
    match update {
        SessionUpdate::Ended(e) => assert_eq!(e.code(), Some(ErrorCode::NOT_FOUND)),
        other => panic!("{other:?}"),
    }
    assert!(sub.next().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn subscribing_twice_or_to_a_missing_session_fails() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let _sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    let again = client
        .subscribe_session(sid.clone(), SubscribeOptions::default())
        .await;
    assert_eq!(again.unwrap_err(), CallError::AlreadySubscribed);
    let other = common::sid();
    let (r, ()) = tokio::join!(
        client.subscribe_session(other.clone(), SubscribeOptions::default()),
        async {
            let req = server.expect("session/subscribe").await;
            server.respond_err(&req.id, ErrorObject::not_found(other.as_str()));
        }
    );
    assert_eq!(r.unwrap_err().code(), Some(ErrorCode::NOT_FOUND));
}

#[tokio::test(start_paused = true)]
async fn dropping_a_subscription_unsubscribes() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    drop(sub);
    let req = server.expect("session/unsubscribe").await;
    assert_eq!(req.params.unwrap()["session_id"], sid.as_str());
    // Subscribing again works, from a caller-held cursor.
    let opts = SubscribeOptions {
        after_seq: Some(0),
        window: None,
    };
    let (sub, p) = tokio::join!(
        client.subscribe_session(sid.clone(), opts),
        server.answer_subscribe(replay(&[], &[], 0))
    );
    assert_eq!(p["after_seq"], 0);
    sub.unwrap();
}

#[tokio::test(start_paused = true)]
async fn the_server_feed_survives_a_reconnect() {
    let (client, mut server, mut conns) = connected().await;
    let (feed, ()) = tokio::join!(client.subscribe_server(), async {
        let req = server.expect("server/subscribe").await;
        server.respond(&req.id, json!({}));
    });
    let mut feed = feed.unwrap();
    assert_eq!(feed.next().await, Some(ServerFeedUpdate::Subscribed));
    let event: ac_protocol::Event = serde_json::from_value(json!({
        "scope": "server", "ts": ts(0), "type": "session.deleted",
        "data": {"session": {"id": "ses_x", "project_id": "prj_x", "agent_id": "mock", "status": "idle",
            "workspace": {"mode": "in_place", "path": "/p"}, "created_at": ts(0), "updated_at": ts(0)}}
    }))
    .unwrap();
    server.event(&event);
    assert!(
        matches!(feed.next().await, Some(ServerFeedUpdate::Event(e)) if e.event_type() == "session.deleted")
    );
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let req = server.expect("server/subscribe").await;
    server.respond(&req.id, json!({}));
    assert_eq!(feed.next().await, Some(ServerFeedUpdate::Subscribed));
    drop(feed);
    server.expect("server/unsubscribe").await;
}

#[tokio::test(start_paused = true)]
async fn every_session_and_the_feed_resubscribe_together() {
    let (client, mut server, mut conns) = connected().await;
    let (a, b) = (sid(), sid());
    let mut sa = mirrored(&client, &mut server, &a, empty_snapshot(&a, 4)).await;
    let mut sb = mirrored(&client, &mut server, &b, empty_snapshot(&b, 9)).await;
    let (feed, ()) = tokio::join!(client.subscribe_server(), async {
        let req = server.expect("server/subscribe").await;
        server.respond(&req.id, json!({}));
    });
    let _feed = feed.unwrap();
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let mut seen = Vec::new();
    for _ in 0..3 {
        let req = server.request().await;
        match req.method.as_str() {
            "server/subscribe" => server.respond(&req.id, json!({})),
            "session/subscribe" => {
                let p = req.params.clone().unwrap();
                let id = SessionId::parse(p["session_id"].as_str().unwrap()).unwrap();
                let last = p["after_seq"].as_u64().unwrap();
                seen.push((id.clone(), last));
                server.respond(&req.id, replay(&[], &[], last));
            }
            other => panic!("unexpected {other}"),
        }
    }
    seen.sort();
    let mut want = vec![(a, 4), (b, 9)];
    want.sort();
    assert_eq!(seen, want);
    assert!(matches!(
        sa.next().await,
        Some((SessionUpdate::Synced(_), Applied::Changed))
    ));
    assert!(matches!(
        sb.next().await,
        Some((SessionUpdate::Synced(_), Applied::Changed))
    ));
}

#[tokio::test(start_paused = true)]
async fn raw_notifications_and_malformed_events() {
    let (client, mut server, _conns) = connected().await;
    let mut raw = client.notifications();
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    // A known type with broken data still advances the cursor.
    server.notify("event", json!({"scope": "session", "session_id": sid, "seq": 1, "ts": ts(0), "type": "turn.started", "data": {"turn": 5}}));
    server.event(&ev(
        &sid,
        Some(2),
        "turn.started",
        json!({"turn": turn(&sid, "trn_1", 0, "running")}),
    ));
    let (update, applied) = sub.next().await.unwrap();
    assert!(matches!(
        update,
        SessionUpdate::Skipped { seq: Some(1), .. }
    ));
    assert_eq!(applied, Applied::Skipped);
    sub.next().await.unwrap();
    assert_eq!(sub.mirror().last_seq(), Some(2));
    assert_eq!(sub.mirror().turns().len(), 1);
    assert_eq!(raw.next().await.unwrap().method, "event");
    assert_eq!(raw.next().await.unwrap().method, "event");
}

#[tokio::test(start_paused = true)]
async fn load_older_pages_through_the_client() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let snap = json!({
        "mode": "snapshot", "session": session_json(&sid),
        "turns": [turn(&sid, "trn_1", 1, "completed")],
        "items": [message("itm_5", "trn_1", "e", "completed", 5)],
        "requests": [], "in_flight": [], "last_seq": 3, "has_older": true,
    });
    let mut sub = mirrored(&client, &mut server, &sid, snap).await;
    let (loaded, ()) = tokio::join!(sub.load_older(&client, Some(1)), async {
        let req = server.expect("session/items").await;
        let p = req.params.clone().unwrap();
        assert_eq!(p["before_item"], "itm_5");
        assert_eq!(p["limit"], 1);
        server.respond(
            &req.id,
            json!({
                "turns": [turn(&sid, "trn_0", 0, "completed")],
                "items": [message("itm_1", "trn_0", "a", "completed", 1)],
                "requests": [], "has_older": false,
            }),
        );
    });
    assert!(loaded.unwrap());
    assert_eq!(sub.mirror().turns().len(), 2);
    assert!(!sub.load_older(&client, None).await.unwrap());
}
