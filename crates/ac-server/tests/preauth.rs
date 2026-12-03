//! What a peer without a token, or with only the read scope, can make the
//! server do (security review 1, SEC-A-1 to SEC-A-4): nothing stored on
//! its say-so, small messages and a short queue until `initialize`, a
//! deadline for it, pairing limits per source, and bounded agent probes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use ac_protocol::ErrorCode;
use ac_protocol::methods::{
    AuthPairRedeem, AuthPairRedeemParams, AuthPairStart, AuthPairStartParams, AuthTokenCreate,
    AuthTokenCreateParams,
};
use ac_protocol::model::Scope;
use ac_server::PeerInfo;
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestError, TestServer};
use ac_store::Idempotency;
use common::wrap::Wrap;
use serde_json::{Value, json};

fn code(e: &TestError) -> ErrorCode {
    e.rpc()
        .unwrap_or_else(|| panic!("an rpc error: {e:?}"))
        .code
}

fn from(addr: &str) -> PeerInfo {
    PeerInfo::network(Some(addr.to_owned()))
}

async fn token(ts: &TestServer, scopes: Vec<Scope>) -> String {
    let mut admin = ts.client().await.unwrap();
    admin
        .call::<AuthTokenCreate>(AuthTokenCreateParams {
            name: "laptop".into(),
            scopes,
            expires_at: None,
            idempotency_key: None,
        })
        .await
        .unwrap()
        .secret
}

async fn pairing_code(ts: &TestServer) -> String {
    let mut admin = ts.client().await.unwrap();
    admin
        .call::<AuthPairStart>(AuthPairStartParams::default())
        .await
        .unwrap()
        .code
}

fn redeem(code: &str) -> AuthPairRedeemParams {
    AuthPairRedeemParams {
        code: code.to_owned(),
        client_name: None,
        idempotency_key: None,
    }
}

/// SEC-A-1: `auth/pair/redeem` before `initialize` stores no idempotency
/// record, whatever key it carries: the key is ignored.
#[tokio::test(start_paused = true)]
async fn calls_before_initialize_store_no_idempotency_records() {
    let ts = TestServer::start().await.unwrap();
    let params = json!({"code": "WRONG-CODE", "idempotency_key": "k".repeat(100)});
    let mut c = ts.raw_client(from("10.0.0.66:4000"));
    let e = c
        .request("auth/pair/redeem", params.clone())
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNAUTHENTICATED);
    // Retrying with the same key and another code is judged afresh, not
    // answered from a record.
    let e = c
        .request(
            "auth/pair/redeem",
            json!({"code": "OTHER-CODE", "idempotency_key": "k".repeat(100)}),
        )
        .await
        .unwrap_err();
    assert!(e.rpc().unwrap().message.contains("pairing code"));
    // (Waiting on the store lets the paused clock run past the initialize
    // deadline, so this comes last.)
    let looked = ts
        .server
        .store()
        .idempotency_lookup("k".repeat(100), "auth/pair/redeem".into(), params)
        .await
        .unwrap();
    assert!(matches!(looked, Idempotency::Miss), "{looked:?}");
    assert_eq!(code(&e), ErrorCode::UNAUTHENTICATED);
}

/// SEC-A-1: a key longer than 128 bytes is refused before the store is
/// touched; 128 bytes is fine.
#[tokio::test(start_paused = true)]
async fn long_idempotency_keys_are_refused() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let create = |key: String| json!({"name": "t", "scopes": ["read"], "idempotency_key": key});
    let e = c
        .request("auth/token/create", create("k".repeat(129)))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::INVALID_PARAMS);
    assert!(format!("{:?}", e.rpc().unwrap()).contains("idempotency_key"));
    let looked = ts
        .server
        .store()
        .idempotency_lookup(
            "k".repeat(129),
            "auth/token/create".into(),
            create("k".repeat(129)),
        )
        .await
        .unwrap();
    assert!(matches!(looked, Idempotency::Miss));
    c.request("auth/token/create", create("k".repeat(128)))
        .await
        .unwrap();
}

/// SEC-A-3: before `initialize`, a network peer's large message is refused
/// and closes the connection.
#[tokio::test(start_paused = true)]
async fn a_large_message_before_initialize_closes_a_network_peer() {
    let ts = TestServer::start().await.unwrap();
    let big = "X".repeat(100 * 1024);
    let mut c = ts.raw_client(from("10.0.0.66:4000"));
    let sent = c.send("auth/pair/redeem", json!({ "code": big })).await;
    assert!(matches!(sent, Err(TestError::Closed)), "{sent:?}");
    c.closed().await.unwrap();

    // The same line on the line framing is refused before it is parsed.
    let conn = ts.server.connect(from("10.0.0.66:4001"));
    let line = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"auth/pair/redeem","params":{{"code":"{big}"}}}}"#
    );
    assert!(conn.send_line(line.as_bytes()).await.is_err());

    // A trusted local peer is not limited.
    let mut local = ts.raw_client(PeerInfo::trusted_local());
    let e = local
        .call::<AuthPairRedeem>(redeem(&big))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNAUTHENTICATED);
    local.initialize(None).await.unwrap();

    // Nor is a network peer once authenticated.
    let secret = token(&ts, vec![Scope::Read]).await;
    let mut c = ts.raw_client(from("10.0.0.7:4000"));
    c.initialize(Some(&secret)).await.unwrap();
    let r = c.request("ping", json!({ "pad": big })).await;
    if let Err(e) = r {
        assert_ne!(code(&e), ErrorCode::UNAUTHENTICATED);
    }
    c.request("ping", json!({})).await.unwrap();
}

/// SEC-A-3: before `initialize`, a network peer may have only two messages
/// waiting; a third closes it.
#[tokio::test(start_paused = true)]
async fn a_burst_before_initialize_closes_a_network_peer() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.raw_client(from("10.0.0.66:4000"));
    let mut results = Vec::new();
    for _ in 0..4 {
        results.push(c.send("auth/pair/redeem", json!({"code": "WRONG"})).await);
    }
    assert!(
        results.iter().any(|r| matches!(r, Err(TestError::Closed))),
        "{results:?}"
    );
    c.closed().await.unwrap();

    // A trusted local peer is not limited.
    let mut local = ts.raw_client(PeerInfo::trusted_local());
    for _ in 0..4 {
        local
            .send("auth/pair/redeem", json!({"code": "WRONG"}))
            .await
            .unwrap();
    }
}

/// SEC-A-2: a network peer that has not completed `initialize` within the
/// limit is closed; a trusted local peer may take its time.
#[tokio::test(start_paused = true)]
async fn a_network_peer_must_initialize_in_time() {
    let ts = TestServer::start().await.unwrap();
    let secret = token(&ts, vec![Scope::Read]).await;
    let mut slow = ts.raw_client(from("10.0.0.66:4000"));
    let mut local = ts.raw_client(PeerInfo::trusted_local());
    let mut quick = ts.raw_client(from("10.0.0.7:4000"));
    quick.initialize(Some(&secret)).await.unwrap();
    tokio::time::sleep(Duration::from_secs(11)).await;
    let r = slow.anonymous_response().await.unwrap();
    let e = r.outcome.unwrap_err();
    assert_eq!(e.code, ErrorCode::UNAUTHENTICATED);
    assert!(e.message.contains("in time"), "{}", e.message);
    slow.closed().await.unwrap();
    local.initialize(None).await.unwrap();
    quick.request("ping", json!({})).await.unwrap();
}

/// SEC-A-4: one peer burning through failed redemptions locks out only
/// itself; a legitimate client elsewhere still redeems a valid code, and
/// the attacker cannot use a valid code either.
#[tokio::test(start_paused = true)]
async fn one_source_cannot_block_pairing_for_everyone() {
    let ts = TestServer::start().await.unwrap();
    let code_a = pairing_code(&ts).await;
    let code_b = pairing_code(&ts).await;
    for n in 0..5 {
        let mut c = ts.raw_client(from(&format!("10.0.0.66:{}", 4000 + n)));
        for _ in 0..5 {
            if c.call::<AuthPairRedeem>(redeem("WRONG-CODE"))
                .await
                .is_err_and(|e| matches!(e, TestError::Closed))
            {
                break;
            }
        }
    }
    let mut attacker = ts.raw_client(from("10.0.0.66:5000"));
    let e = attacker
        .call::<AuthPairRedeem>(redeem(&code_a))
        .await
        .unwrap_err();
    assert!(e.rpc().unwrap().message.contains("too many"));

    let mut owner = ts.raw_client(from("10.0.0.7:4000"));
    let paired = owner.call::<AuthPairRedeem>(redeem(&code_b)).await.unwrap();
    owner.initialize(Some(&paired.secret)).await.unwrap();
}

async fn probe(c: &mut TestClient) {
    let r: Value = c
        .request("agent/probe", json!({"agent_id": "w"}))
        .await
        .unwrap();
    assert_eq!(r["agent"]["availability"], "available");
}

/// Read scope: `agent/probe` starts the agent's program, so repeated
/// probes within a few seconds share one.
#[tokio::test(start_paused = true)]
async fn a_read_token_cannot_start_probes_without_bound() {
    let wrap = Wrap::new("wrap");
    let ts = TestServer::builder()
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .start()
        .await
        .unwrap();
    let secret = token(&ts, vec![Scope::Read]).await;
    let mut c: TestClient = ts.raw_client(from("10.0.0.7:4000"));
    c.initialize(Some(&secret)).await.unwrap();
    for _ in 0..10 {
        probe(&mut c).await;
    }
    assert_eq!(wrap.hooks.probes.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_secs(6)).await;
    probe(&mut c).await;
    assert_eq!(wrap.hooks.probes.load(Ordering::SeqCst), 2);
}
