//! Store maintenance on a timer, token expiry, the server-wide pairing
//! limit and probe timeouts.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ac_protocol::methods::{
    AuthPairRedeem, AuthPairRedeemParams, AuthPairStart, AuthPairStartParams, AuthTokenCreate,
    AuthTokenCreateParams, AuthTokenList, AuthTokenListParams,
};
use ac_protocol::model::Scope;
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{ErrorCode, Timestamp};
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use ac_server::{Clock, Limits, PeerInfo};
use common::wrap::Wrap;
use common::*;
use serde_json::json;

struct ManualClock(Mutex<Timestamp>);

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

impl ManualClock {
    fn advance(&self, d: Duration) {
        let mut now = self.0.lock().unwrap();
        *now = Timestamp::from_unix_millis(now.unix_millis() + d.as_millis() as i64).unwrap();
    }
}

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

async fn token_expiring(admin: &mut TestClient, at: Timestamp) -> String {
    admin
        .call::<AuthTokenCreate>(AuthTokenCreateParams {
            name: "short".into(),
            scopes: vec![Scope::Read],
            expires_at: Some(at),
            idempotency_key: None,
        })
        .await
        .unwrap()
        .secret
}

#[tokio::test(start_paused = true)]
async fn maintenance_prunes_on_a_timer_and_closes_expired_tokens() {
    let clock = Arc::new(ManualClock(Mutex::new(Timestamp::now())));
    let limits = Limits {
        maintenance_interval: Duration::from_secs(60),
        event_retention: Duration::from_secs(3600),
        event_keep_latest: 1,
        ..Limits::default()
    };
    let ts = TestServer::builder()
        .clock(clock.clone())
        .limits(limits)
        .start()
        .await
        .unwrap();
    let mut admin = ts.client().await.unwrap();
    let s = create(&ts, &mut admin, "mock").await;
    subscribe(&mut admin, &s.id, None).await;
    run_turn(&mut admin, &s.id, "one").await;
    run_turn(&mut admin, &s.id, "two").await;

    let now = clock.now();
    let soon = Timestamp::from_unix_millis(now.unix_millis() + 30_000).unwrap();
    let secret = token_expiring(&mut admin, soon).await;
    let mut user = ts.raw_client(PeerInfo::network(Some("127.0.0.1:5000".into())));
    user.initialize(Some(&secret)).await.unwrap();
    // A replay from the start works before maintenance.
    let r = subscribe(&mut admin, &s.id, Some(0)).await;
    assert!(matches!(r, SessionSubscribeResult::Replay(_)));

    // A day later on the wall clock, after one interval on Tokio's clock.
    clock.advance(Duration::from_secs(24 * 3600));
    tokio::time::sleep(Duration::from_secs(61)).await;
    user.closed().await.unwrap();
    let tokens = admin
        .call::<AuthTokenList>(AuthTokenListParams::default())
        .await
        .unwrap()
        .tokens;
    assert!(tokens.is_empty(), "the expired token was pruned");
    // Old events were pruned, so a replay from the start is a snapshot.
    let r = subscribe(&mut admin, &s.id, Some(0)).await;
    assert!(matches!(r, SessionSubscribeResult::Snapshot(_)));
    // And it runs again on the next interval without trouble.
    tokio::time::sleep(Duration::from_secs(61)).await;
    ts.server.run_maintenance().await;
}

#[tokio::test(start_paused = true)]
async fn a_request_with_an_expired_token_closes_the_connection() {
    let clock = Arc::new(ManualClock(Mutex::new(Timestamp::now())));
    let ts = TestServer::builder()
        .clock(clock.clone())
        .maintenance_off()
        .start()
        .await
        .unwrap();
    let mut admin = ts.client().await.unwrap();
    let soon = Timestamp::from_unix_millis(clock.now().unix_millis() + 10_000).unwrap();
    let secret = token_expiring(&mut admin, soon).await;
    let mut user = ts.raw_client(PeerInfo::network(None));
    user.initialize(Some(&secret)).await.unwrap();
    user.request("ping", json!({})).await.unwrap();
    clock.advance(Duration::from_secs(11));
    let e = user.request("ping", json!({})).await.unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNAUTHENTICATED);
    user.closed().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn failed_pairing_attempts_are_limited_across_connections() {
    let limits = Limits {
        pairing_attempts_global: 3,
        pairing_window: Duration::from_secs(60),
        ..Limits::default()
    };
    let ts = TestServer::builder().limits(limits).start().await.unwrap();
    let mut admin = ts.client().await.unwrap();
    let pair = admin
        .call::<AuthPairStart>(AuthPairStartParams::default())
        .await
        .unwrap();
    let redeem = |code: String| AuthPairRedeemParams {
        code,
        client_name: None,
        idempotency_key: None,
    };
    // Three connections, one wrong guess each.
    for _ in 0..3 {
        let mut c = ts.raw_client(PeerInfo::network(None));
        let e = c
            .call::<AuthPairRedeem>(redeem("WRONG-CODE".into()))
            .await
            .unwrap_err();
        assert_eq!(code(&e), ErrorCode::UNAUTHENTICATED);
    }
    // A fourth is refused even with the right code.
    let mut c = ts.raw_client(PeerInfo::network(None));
    let e = c
        .call::<AuthPairRedeem>(redeem(pair.code.clone()))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNAUTHENTICATED);
    assert!(e.rpc().unwrap().message.contains("too many"));
    // Once the window has passed, the right code works (on a new
    // connection: an unauthenticated one does not wait that long).
    tokio::time::sleep(Duration::from_secs(61)).await;
    c.closed().await.unwrap();
    let mut c = ts.raw_client(PeerInfo::network(None));
    let got = c.call::<AuthPairRedeem>(redeem(pair.code)).await.unwrap();
    assert!(!got.secret.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_probe_that_hangs_times_out() {
    let wrap = Wrap::new("wrap");
    wrap.hooks.hang_probe.store(true, Ordering::SeqCst);
    let limits = Limits {
        probe_timeout: Duration::from_secs(2),
        ..Limits::default()
    };
    let ts = TestServer::builder()
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .limits(limits)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let r = c
        .request("agent/probe", json!({"agent_id": "w"}))
        .await
        .unwrap();
    // Failing, with the reason: not "not installed".
    assert_eq!(r["agent"]["availability"], "error");
    assert!(
        r["agent"]["probe"]["message"]
            .as_str()
            .unwrap()
            .contains("did not finish")
    );
    // The server-wide probe is bounded too.
    ts.server.probe_agents().await;
}
