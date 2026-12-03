//! Regression tests from review: secrets stay out of `Debug` output, and a
//! mirrored subscription always starts from a snapshot.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_client::{Applied, Client, SessionUpdate, SubscribeOptions, SyncState};
use common::*;
use serde_json::json;

#[test]
fn config_debug_hides_the_token_and_pairing_code() {
    let cfg = config().with_pairing_code("ABCD-1234");
    let shown = format!("{cfg:?}");
    assert!(!shown.contains("act_test"), "{shown}");
    assert!(!shown.contains("ABCD-1234"), "{shown}");
    assert!(shown.contains("redacted"), "{shown}");
}

#[tokio::test(start_paused = true)]
async fn client_debug_hides_the_paired_secret() {
    let (c, mut conns) = connector();
    let mut cfg = config().with_pairing_code("ABCD-1234");
    cfg.token = None;
    let (client, _server) = tokio::join!(Client::connect(cfg, c), async {
        let mut s = accept(&mut conns).await;
        let redeem = s.expect("auth/pair/redeem").await;
        s.respond(&redeem.id, json!({
            "token": {"id": "tok_1", "name": "test-client", "scopes": ["read"], "created_at": ts(0)},
            "secret": "act_paired_secret",
        }));
        s.handshake().await;
        s
    });
    let client = client.unwrap();
    assert_eq!(client.paired_token().as_deref(), Some("act_paired_secret"));
    for shown in [
        format!("{client:?}"),
        format!("{:?}", client.status()),
        format!("{:?}", client.handshake().unwrap()),
    ] {
        assert!(!shown.contains("act_paired_secret"), "{shown}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_mirrored_subscription_ignores_after_seq_and_syncs_from_a_snapshot() {
    let (c, mut conns) = connector();
    let (client, mut server) = tokio::join!(Client::connect(config(), c), async {
        let mut s = accept(&mut conns).await;
        s.handshake().await;
        s
    });
    let client = client.unwrap();
    let sid = sid();
    let options = SubscribeOptions {
        after_seq: Some(7),
        window: None,
    };
    let (sub, params) = tokio::join!(
        client.subscribe_mirrored(sid.clone(), options),
        server.answer_subscribe(empty_snapshot(&sid, 7))
    );
    // A fresh mirror cannot apply a replay, so it must not ask for one.
    assert_eq!(params.get("after_seq"), None);
    let mut sub = sub.unwrap();
    let (update, applied) = sub.next().await.unwrap();
    assert!(matches!(update, SessionUpdate::Synced(_)));
    assert_eq!(applied, Applied::Changed);
    assert_eq!(sub.mirror().sync_state(), &SyncState::Synced);
    server.event(&ev(
        &sid,
        Some(8),
        "session.updated",
        json!({"title": "renamed"}),
    ));
    let (_, applied) = sub.next().await.unwrap();
    assert_eq!(applied, Applied::Changed);
    assert_eq!(sub.mirror().last_seq(), Some(8));
}
