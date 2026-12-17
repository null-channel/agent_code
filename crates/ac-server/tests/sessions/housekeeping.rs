//! Store maintenance on a timer, token expiry, the server-wide pairing
//! limit and probe timeouts.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::wrap::Wrap;
use crate::common::*;
use ac_protocol::events::EventPayload;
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
async fn archive_after_two_weeks_of_inactivity_and_allow_restore() {
    let clock = Arc::new(ManualClock(Mutex::new(Timestamp::now())));
    let ts = TestServer::builder()
        .clock(clock.clone())
        .maintenance_off()
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let old = create(&ts, &mut c, "mock").await;
    let recent = create(&ts, &mut c, "mock").await;
    let running = create(&ts, &mut c, "mock").await;
    start(&mut c, &running.id, "script: interrupt").await;
    let waiting = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &waiting.id, None).await;
    start(&mut c, &waiting.id, "script: permission").await;
    c.until("request.opened").await.unwrap();

    clock.advance(Duration::from_secs(14 * 86400));
    subscribe(&mut c, &recent.id, None).await;
    run_turn(&mut c, &recent.id, "still using this").await;
    ts.server.run_maintenance().await;
    let list = c.request("session/list", json!({})).await.unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 4);

    let mut watcher = ts.client().await.unwrap();
    subscribe(&mut watcher, &old.id, None).await;
    watcher
        .request("server/subscribe", json!({}))
        .await
        .unwrap();
    clock.advance(Duration::from_millis(1));
    ts.server.run_maintenance().await;
    let events = watcher.until("session.changed").await.unwrap();
    assert_eq!(types(&events), ["session.updated", "session.changed"]);
    assert!(
        matches!(&events[0].payload, EventPayload::SessionUpdated(p) if p.archived == Some(true))
    );
    assert!(
        matches!(&events[1].payload, EventPayload::SessionChanged(d) if d.session.id == old.id && d.session.archived)
    );

    let list = c.request("session/list", json!({})).await.unwrap();
    let visible = list["items"].as_array().unwrap();
    assert_eq!(visible.len(), 3);
    for s in [&running, &waiting, &recent] {
        assert!(visible.iter().any(|item| item["id"] == s.id.as_str()));
    }
    c.request(
        "session/update",
        json!({"session_id": old.id, "archived": false}),
    )
    .await
    .unwrap();
    ts.server.run_maintenance().await;
    let list = c.request("session/list", json!({})).await.unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn startup_archives_once_without_waking_old_sessions() {
    let clock = Arc::new(ManualClock(Mutex::new(Timestamp::now())));
    let ts = TestServer::builder()
        .clock(clock.clone())
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let old = create(&ts, &mut c, "mock").await;
    let store = ts.server.store().clone();
    ts.server.shutdown().await;
    drop(c);
    drop(ts);

    clock.advance(Duration::from_secs(15 * 86400));
    let ts = TestServer::builder()
        .store(store.clone())
        .clock(clock.clone())
        .background_repair()
        .start()
        .await
        .unwrap();
    ts.server.wait_repaired().await;
    assert_eq!(ts.server.live_sessions(), 0);
    let archived = store.session(old.id.clone()).await.unwrap().unwrap();
    assert!(archived.archived);
    assert_eq!(archived.last_seq, old.last_seq + 1);
    clock.advance(Duration::from_secs(15 * 86400));
    ts.server.run_maintenance().await;
    assert_eq!(store.session(old.id).await.unwrap(), Some(archived));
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

#[tokio::test]
async fn idle_git_sessions_survive_maintenance_and_startup_without_a_merge() {
    let clock = Arc::new(ManualClock(Mutex::new(Timestamp::now())));
    let repo = crate::common::git::Repo::new();
    let ts = repo.server().clock(clock.clone()).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let here = create(&ts, &mut c, "mock").await;
    let tree = c
        .request(
            "session/create",
            json!({
                "project_id":ts.project.id, "agent_id":"mock",
                "workspace":{"mode":"worktree"}
            }),
        )
        .await
        .unwrap();
    let sid = serde_json::from_value(tree["session"]["id"].clone()).unwrap();
    let store = ts.server.store().clone();
    clock.advance(Duration::from_secs(15 * 86400));
    ts.server.run_maintenance().await;
    for id in [&here.id, &sid] {
        assert!(!store.session(id.clone()).await.unwrap().unwrap().archived);
    }
    ts.server.shutdown().await;
    drop(c);
    drop(ts);
    let ts = repo
        .server()
        .store(store.clone())
        .clock(clock)
        .start()
        .await
        .unwrap();
    ts.server.wait_repaired().await;
    for id in [here.id, sid] {
        assert!(!store.session(id).await.unwrap().unwrap().archived);
    }
}
