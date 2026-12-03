//! Hardening from review: the reconnect backoff survives connections that
//! drop at once, failed resubscribes are retried unless they cannot heal,
//! buffers are bounded, sends time out, and replays with holes are replaced
//! by snapshots. Against the scripted fake server under a paused clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::convert::Infallible;
use std::time::Duration;

use ac_client::memory::MemoryTransport;
use ac_client::{
    Applied, BoxError, BoxTransport, Client, ClientConfig, ConnectError, ConnectionStatus,
    Connector, MirroredSession, Resync, ServerFeedUpdate, SessionMirror, SessionUpdate,
    SubscribeOptions, SyncState,
};
use ac_protocol::jsonrpc::{Message, RpcResponse};
use ac_protocol::methods::{Ping, PingParams};
use ac_protocol::model::Scope;
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{ErrorCode, ErrorObject, SessionId};
use common::*;
use futures::channel::mpsc as fmpsc;
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;

async fn connected_with(
    cfg: ClientConfig,
) -> (Client, ServerConn, mpsc::UnboundedReceiver<MemoryTransport>) {
    let (c, mut conns) = connector();
    let (client, server) = tokio::join!(Client::connect(cfg, c), async {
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
    let (sub, _) = tokio::join!(
        client.subscribe_mirrored(sid.clone(), SubscribeOptions::default()),
        server.answer_subscribe(snapshot)
    );
    let mut sub = sub.unwrap();
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    sub
}

fn renamed(sid: &SessionId, seq: u64) -> ac_protocol::Event {
    ev(
        sid,
        Some(seq),
        "session.updated",
        json!({"title": format!("t{seq}")}),
    )
}

fn server_event(n: u64) -> ac_protocol::Event {
    serde_json::from_value(json!({
        "scope": "server", "ts": ts(0), "type": "galaxy.expanded",
        "data": {"n": n},
    }))
    .unwrap()
}

/// Lets the connection task handle everything already sent to it.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

async fn next_disconnect(client: &Client) -> (String, Option<Duration>) {
    let mut status = client.status_watch();
    let s = status
        .wait_for(|s| matches!(s, ConnectionStatus::Disconnected { .. }))
        .await
        .unwrap()
        .clone();
    match s {
        ConnectionStatus::Disconnected { reason, retry_in } => (reason, retry_in),
        _ => unreachable!(),
    }
}

// --- 1. Reconnect storm -----------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_connection_that_drops_at_once_counts_as_a_failed_attempt() {
    let (c, mut conns) = connector();
    let mut cfg = config();
    cfg.backoff.max_attempts = Some(3);
    let client = Client::start(cfg, c);
    let mut delays = Vec::new();
    for _ in 0..3 {
        let mut s = accept(&mut conns).await;
        s.handshake().await;
        client.wait_connected().await.unwrap();
        s.drop_connection();
        delays.push(next_disconnect(&client).await.1);
    }
    // The delays grow instead of restarting at 250 ms, and the attempt
    // limit applies.
    assert_eq!(
        delays,
        [
            Some(Duration::from_millis(250)),
            Some(Duration::from_millis(500)),
            None
        ]
    );
    let err = client.wait_connected().await.unwrap_err();
    assert!(
        matches!(err, ConnectError::GaveUp { attempts: 3, ref last } if last == "connection closed"),
        "{err:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_stays_up_resets_the_backoff() {
    let (c, mut conns) = connector();
    let mut cfg = config();
    cfg.backoff.max_attempts = Some(2);
    let stable_after = cfg.stable_after;
    let client = Client::start(cfg, c);
    let mut s = accept(&mut conns).await;
    s.handshake().await;
    client.wait_connected().await.unwrap();
    s.drop_connection();
    assert_eq!(
        next_disconnect(&client).await.1,
        Some(Duration::from_millis(250))
    );
    let mut s = accept(&mut conns).await;
    s.handshake().await;
    client.wait_connected().await.unwrap();
    tokio::time::sleep(stable_after).await;
    s.drop_connection();
    // Without the reset this would be the second failure and the last.
    assert_eq!(
        next_disconnect(&client).await.1,
        Some(Duration::from_millis(250))
    );
    let mut s = accept(&mut conns).await;
    s.handshake().await;
    assert_eq!(client.wait_connected().await.unwrap().connection, 3);
}

// --- 2. Resubscribe errors ----------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_passing_resubscribe_error_is_retried_with_backoff() {
    let (client, mut server, mut conns) = connected_with(config()).await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    server.event(&renamed(&sid, 1));
    sub.next().await.unwrap();
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    for attempt in 1..=2u32 {
        let req = server.expect("session/subscribe").await;
        assert_eq!(req.params.as_ref().unwrap()["after_seq"], 1);
        server.respond_err(&req.id, ErrorObject::internal("database busy"));
        match sub.next().await.unwrap().0 {
            SessionUpdate::Resyncing(Resync::Retrying { error, retry_in }) => {
                assert_eq!(error.code(), Some(ErrorCode::INTERNAL_ERROR));
                assert_eq!(retry_in, Duration::from_millis(250) * attempt);
            }
            other => panic!("{other:?}"),
        }
    }
    let p = server
        .answer_subscribe(replay(&[renamed(&sid, 2)], &[], 2))
        .await;
    assert_eq!(p["after_seq"], 1);
    let (update, applied) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    assert_eq!(applied, Applied::Changed);
    assert_eq!(sub.mirror().last_seq(), Some(2));
    // Live again.
    server.event(&renamed(&sid, 3));
    sub.next().await.unwrap();
    assert_eq!(sub.mirror().last_seq(), Some(3));
}

#[tokio::test(start_paused = true)]
async fn errors_that_cannot_heal_end_the_subscription() {
    for err in [
        ErrorObject::forbidden(Scope::Read),
        ErrorObject::unauthenticated("token revoked"),
        ErrorObject::not_found("ses_gone"),
    ] {
        let (client, mut server, _conns) = connected_with(config()).await;
        let sid = sid();
        let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
        // A resubscribe after `sync.lost`.
        server.event(&ev(
            &sid,
            None,
            "sync.lost",
            json!({"reason": "queue full"}),
        ));
        sub.next().await.unwrap();
        let req = server.expect("session/subscribe").await;
        server.respond_err(&req.id, err.clone());
        match sub.next().await.unwrap().0 {
            SessionUpdate::Ended(e) => assert_eq!(e.code(), Some(err.code)),
            other => panic!("{other:?}"),
        }
        assert!(sub.next().await.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn a_passing_server_feed_error_is_retried() {
    let (client, mut server, mut conns) = connected_with(config()).await;
    let (feed, ()) = tokio::join!(client.subscribe_server(), async {
        let req = server.expect("server/subscribe").await;
        server.respond(&req.id, json!({}));
    });
    let mut feed = feed.unwrap();
    assert_eq!(feed.next().await, Some(ServerFeedUpdate::Subscribed));
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let req = server.expect("server/subscribe").await;
    server.respond_err(&req.id, ErrorObject::internal("busy"));
    match feed.next().await.unwrap() {
        ServerFeedUpdate::Resyncing { error, retry_in } => {
            assert_eq!(error.code(), Some(ErrorCode::INTERNAL_ERROR));
            assert_eq!(retry_in, Duration::from_millis(250));
        }
        other => panic!("{other:?}"),
    }
    let req = server.expect("server/subscribe").await;
    server.respond(&req.id, json!({}));
    assert_eq!(feed.next().await, Some(ServerFeedUpdate::Subscribed));
}

// --- 3. Bounded buffers -------------------------------------------------------

fn small_buffers() -> ClientConfig {
    let mut cfg = config();
    cfg.event_buffer = 4;
    cfg
}

#[tokio::test(start_paused = true)]
async fn a_lagging_session_consumer_gets_one_resynchronised_update() {
    let (client, mut server, _conns) = connected_with(small_buffers()).await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    for seq in 1..=3 {
        server.event(&renamed(&sid, seq));
    }
    sub.next().await.unwrap();
    sub.next().await.unwrap();
    assert_eq!(sub.mirror().last_seq(), Some(2));
    // The consumer stops reading while the server streams on.
    for seq in 4..=12 {
        server.event(&renamed(&sid, seq));
    }
    // Event 7 found the buffer full (3 to 6): those were dropped and the
    // client resubscribed from what the consumer took.
    let req = server.expect("session/subscribe").await;
    assert_eq!(req.params.as_ref().unwrap()["after_seq"], 2);
    let missed: Vec<_> = (3..=12).map(|seq| renamed(&sid, seq)).collect();
    server.respond(&req.id, replay(&missed, &[], 12));
    server.event(&renamed(&sid, 13));
    let (update, _) = sub.next().await.unwrap();
    assert_eq!(
        update,
        SessionUpdate::Resyncing(Resync::Lagged { dropped: 5 })
    );
    let (update, applied) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    assert_eq!(applied, Applied::Changed);
    assert_eq!(sub.mirror().last_seq(), Some(12));
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Event(ref e) if e.seq == Some(13)));
    assert_eq!(sub.mirror().last_seq(), Some(13));
    assert_eq!(
        sub.mirror().session().unwrap().title.as_deref(),
        Some("t13")
    );
    assert_eq!(sub.subscription().dropped(), 4);
    assert_eq!(sub.mirror().sync_state(), &SyncState::Synced);
}

#[tokio::test(start_paused = true)]
async fn a_lagging_feed_consumer_is_resubscribed() {
    let (client, mut server, _conns) = connected_with(small_buffers()).await;
    let (feed, ()) = tokio::join!(client.subscribe_server(), async {
        let req = server.expect("server/subscribe").await;
        server.respond(&req.id, json!({}));
    });
    let mut feed = feed.unwrap();
    assert_eq!(feed.next().await, Some(ServerFeedUpdate::Subscribed));
    for n in 1..=6 {
        server.event(&server_event(n));
    }
    settle().await;
    assert_eq!(
        feed.next().await,
        Some(ServerFeedUpdate::Lagged { dropped: 5 })
    );
    assert_eq!(feed.next().await, Some(ServerFeedUpdate::Subscribed));
    match feed.next().await.unwrap() {
        ServerFeedUpdate::Event(e) => {
            assert_eq!(serde_json::to_value(&e).unwrap()["data"]["n"], 6);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(feed.dropped(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_lagging_raw_consumer_keeps_the_newest() {
    let (client, server, _conns) = connected_with(small_buffers()).await;
    let mut raw = client.notifications();
    settle().await;
    for n in 1..=6 {
        server.notify("custom/tick", json!({"n": n}));
    }
    settle().await;
    for n in [5, 6] {
        assert_eq!(raw.next().await.unwrap().params.unwrap()["n"], n);
    }
    assert_eq!(raw.dropped(), 4);
}

// --- 4. Send timeout ----------------------------------------------------------

/// The server's ends of one connection whose client-to-server direction
/// holds a single message: a server that stops reading blocks the client.
type Stalled = (fmpsc::Receiver<Message>, fmpsc::UnboundedSender<Message>);

struct StallingConnector(mpsc::UnboundedSender<Stalled>);

impl Connector for StallingConnector {
    fn connect(&self) -> BoxFuture<'static, Result<BoxTransport, BoxError>> {
        let (c2s_tx, c2s_rx) = fmpsc::channel::<Message>(0);
        let (s2c_tx, s2c_rx) = fmpsc::unbounded::<Message>();
        let sent = self.0.send((c2s_rx, s2c_tx));
        let t = BoxTransport::from_parts(s2c_rx.map(Ok::<_, Infallible>), c2s_tx);
        async move {
            sent.map_err(|_| BoxError::from("test gone"))?;
            Ok(t)
        }
        .boxed()
    }
}

async fn stalled_handshake(conns: &mut mpsc::UnboundedReceiver<Stalled>) -> Stalled {
    let (mut rx, tx) = conns.recv().await.unwrap();
    let Some(Message::Request(init)) = rx.next().await else {
        panic!("expected initialize");
    };
    assert_eq!(init.method, "initialize");
    tx.unbounded_send(Message::Response(RpcResponse::success(
        init.id,
        init_result(),
    )))
    .unwrap();
    (rx, tx)
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_stops_reading_fails_the_send_and_reconnects() {
    let (tx, mut conns) = mpsc::unbounded_channel();
    let cfg = config();
    let send_timeout = cfg.send_timeout;
    let client = Client::start(cfg, StallingConnector(tx));
    let _first = stalled_handshake(&mut conns).await;
    client.wait_connected().await.unwrap();
    let started = tokio::time::Instant::now();
    // Three calls: the first fills the transport, the second blocks.
    let calls: Vec<_> = (0..3)
        .map(|_| {
            let c = client.clone();
            tokio::spawn(async move { c.call::<Ping>(PingParams {}).await })
        })
        .collect();
    let (reason, retry_in) = next_disconnect(&client).await;
    assert!(reason.contains("send timed out"), "{reason}");
    assert!(retry_in.is_some());
    assert!(started.elapsed() >= send_timeout);
    // The next connection reads; the calls are sent again and answered.
    let (mut rx, tx) = stalled_handshake(&mut conns).await;
    for _ in 0..3 {
        let Some(Message::Request(req)) = rx.next().await else {
            panic!("expected a request");
        };
        assert_eq!(req.method, "ping");
        tx.unbounded_send(Message::Response(RpcResponse::success(req.id, json!({}))))
            .unwrap();
    }
    for call in calls {
        assert!(call.await.unwrap().is_ok());
    }
}

// --- 5. Replays ---------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_replay_with_a_gap_is_replaced_by_a_snapshot() {
    let (client, mut server, mut conns) = connected_with(config()).await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid, empty_snapshot(&sid, 0)).await;
    server.event(&renamed(&sid, 1));
    sub.next().await.unwrap();
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let holed = [renamed(&sid, 2), renamed(&sid, 4)];
    let p = server.answer_subscribe(replay(&holed, &[], 4)).await;
    assert_eq!(p["after_seq"], 1);
    // The client asks for a snapshot instead of delivering the hole.
    let p = server.answer_subscribe(empty_snapshot(&sid, 4)).await;
    assert_eq!(p.get("after_seq"), None);
    let (update, applied) = sub.next().await.unwrap();
    assert!(matches!(
        update,
        SessionUpdate::Synced(SessionSubscribeResult::Snapshot(_))
    ));
    assert_eq!(applied, Applied::Changed);
    assert_eq!(sub.mirror().last_seq(), Some(4));
    assert_eq!(sub.mirror().sync_state(), &SyncState::Synced);
}

#[tokio::test(start_paused = true)]
async fn a_mirror_that_cannot_apply_a_result_asks_for_a_snapshot() {
    let (client, mut server, _conns) = connected_with(config()).await;
    let sid = sid();
    let opts = SubscribeOptions {
        after_seq: Some(0),
        window: None,
    };
    let (sub, _) = tokio::join!(
        client.subscribe_session(sid.clone(), opts),
        server.answer_subscribe(replay(&[], &[], 0))
    );
    // A fresh mirror cannot use the replay the caller's cursor brought.
    let mut sub = MirroredSession::new(sub.unwrap(), SessionMirror::new(sid.clone()));
    let (_, applied) = sub.next().await.unwrap();
    assert_eq!(applied, Applied::NotSynced);
    let p = server.answer_subscribe(empty_snapshot(&sid, 3)).await;
    assert_eq!(p.get("after_seq"), None);
    let (_, applied) = sub.next().await.unwrap();
    assert_eq!(applied, Applied::Changed);
    assert_eq!(sub.mirror().last_seq(), Some(3));
}

#[test]
fn a_replay_never_moves_the_cursor_back() {
    let sid = sid();
    let mut m = SessionMirror::new(sid.clone());
    let snap: SessionSubscribeResult = serde_json::from_value(empty_snapshot(&sid, 0)).unwrap();
    m.apply_subscribe_result(&snap);
    for seq in 1..=5 {
        m.apply_event(&renamed(&sid, seq));
    }
    let stale: SessionSubscribeResult =
        serde_json::from_value(replay(&[renamed(&sid, 3)], &[], 3)).unwrap();
    assert_eq!(m.apply_subscribe_result(&stale), Applied::Changed);
    assert_eq!(m.last_seq(), Some(5));
    assert_eq!(m.session().unwrap().last_seq, 5);
    assert_eq!(m.sync_state(), &SyncState::Synced);
    // Live events go on from the held cursor.
    assert_eq!(m.apply_event(&renamed(&sid, 6)), Applied::Changed);
    assert_eq!(m.last_seq(), Some(6));
}
