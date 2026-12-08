//! `unavailable`: a session on another computer that is not connected.
//! The error names the computer; a resubscribe that meets it waits for
//! `machine.changed` instead of retrying on the backoff's timer, and never
//! uses up the attempts. Against the scripted fake server under a paused
//! clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_client::memory::MemoryTransport;
use ac_client::{
    CallError, Client, ClientConfig, MirroredSession, Resync, SessionUpdate, SubscribeOptions,
};
use ac_protocol::methods::{SessionGet, SessionGetParams};
use ac_protocol::{ErrorCode, ErrorObject, SessionId};
use common::*;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;

const MACHINE: &str = "mch_0123456789abcdef";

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

async fn mirrored(client: &Client, server: &mut ServerConn, sid: &SessionId) -> MirroredSession {
    let (sub, _) = tokio::join!(
        client.subscribe_mirrored(sid.clone(), SubscribeOptions::default()),
        server.answer_subscribe(empty_snapshot(sid, 0))
    );
    let mut sub = sub.unwrap();
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    sub
}

fn machine_changed(status: &str, removed: bool) -> ac_protocol::Event {
    serde_json::from_value(json!({
        "scope": "server", "ts": ts(0), "type": "machine.changed",
        "data": {
            "machine": {
                "id": MACHINE, "name": "laptop", "target": {"ssh": {"host": "laptop"}},
                "status": status, "created_at": ts(0),
            },
            "removed": removed,
        },
    }))
    .unwrap()
}

/// Sends `sync.lost` and fails the resubscribe that follows with
/// `unavailable`; returns the delay the consumer was told.
async fn lose_to_unavailable(
    server: &mut ServerConn,
    sub: &mut MirroredSession,
    sid: &SessionId,
) -> Duration {
    server.event(&ev(sid, None, "sync.lost", json!({"reason": "lost"})));
    sub.next().await.unwrap();
    let req = server.expect("session/subscribe").await;
    server.respond_err(&req.id, ErrorObject::unavailable(MACHINE));
    match sub.next().await.unwrap().0 {
        SessionUpdate::Resyncing(Resync::Retrying { error, retry_in }) => {
            assert_eq!(error.unavailable_machine(), Some(MACHINE));
            retry_in
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_error_names_the_computer_that_is_not_connected() {
    let (client, mut server, _conns) = connected_with(config()).await;
    let sid = sid();
    let (r, ()) = tokio::join!(
        client.call::<SessionGet>(SessionGetParams {
            session_id: sid.clone()
        }),
        async {
            let req = server.expect("session/get").await;
            server.respond_err(&req.id, ErrorObject::unavailable(MACHINE));
        }
    );
    let e = r.unwrap_err();
    assert!(e.is_unavailable());
    assert_eq!(e.code(), Some(ErrorCode::UNAVAILABLE));
    assert_eq!(e.unavailable_machine(), Some(MACHINE));
    // Other errors are not `unavailable`.
    let other = CallError::Rpc(ErrorObject::not_found("ses_x"));
    assert!(!other.is_unavailable());
    assert_eq!(other.unavailable_machine(), None);
    assert_eq!(CallError::Timeout.unavailable_machine(), None);
}

#[tokio::test(start_paused = true)]
async fn a_resubscribe_waits_for_its_computer_to_come_back() {
    let (client, mut server, _conns) = connected_with(config()).await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid).await;
    let retry_in = lose_to_unavailable(&mut server, &mut sub, &sid).await;
    // The longest delay: a fallback, not a schedule.
    assert_eq!(retry_in, Duration::from_secs(30));
    let before = Instant::now();
    // Still connecting: nothing happens.
    server.event(&machine_changed("connecting", false));
    tokio::time::sleep(Duration::from_secs(1)).await;
    // Back: the resubscribe goes out at once.
    server.event(&machine_changed("connected", false));
    let p: Value = server.answer_subscribe(empty_snapshot(&sid, 0)).await;
    assert!(
        before.elapsed() < Duration::from_secs(5),
        "{:?}",
        before.elapsed()
    );
    assert_eq!(p["session_id"], json!(sid));
    let (update, _) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
}

#[tokio::test(start_paused = true)]
async fn unavailable_never_uses_up_the_attempts() {
    let mut cfg = config();
    cfg.backoff.max_attempts = Some(2);
    let (client, mut server, _conns) = connected_with(cfg).await;
    let sid = sid();
    let mut sub = mirrored(&client, &mut server, &sid).await;
    lose_to_unavailable(&mut server, &mut sub, &sid).await;
    // Without a feed, the fallback timer retries; it may fail many times.
    for _ in 0..4 {
        let req = server.expect("session/subscribe").await;
        server.respond_err(&req.id, ErrorObject::unavailable(MACHINE));
        match sub.next().await.unwrap().0 {
            SessionUpdate::Resyncing(Resync::Retrying { .. }) => {}
            other => panic!("{other:?}"),
        }
    }
    // Removed: resubscribed at once, and `not_found` ends it.
    server.event(&machine_changed("disconnected", true));
    let req = server.expect("session/subscribe").await;
    server.respond_err(&req.id, ErrorObject::not_found(sid.as_str()));
    match sub.next().await.unwrap().0 {
        SessionUpdate::Ended(e) => assert_eq!(e.code(), Some(ErrorCode::NOT_FOUND)),
        other => panic!("{other:?}"),
    }
}
