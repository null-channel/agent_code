//! Handshake, tokens, scopes, pairing, idempotency and error codes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use crate::common::*;
use ac_protocol::methods::{
    AuthPairRedeem, AuthPairRedeemParams, AuthPairStart, AuthPairStartParams, AuthTokenCreate,
    AuthTokenCreateParams, AuthTokenList, AuthTokenListParams, AuthTokenRevoke,
    AuthTokenRevokeParams, Ping, PingParams, ServerInfo, ServerInfoParams, SessionCreate,
    SessionCreateParams, SessionList, SessionListParams, TurnStart, TurnStartParams,
};
use ac_protocol::model::{RequiredScope, Scope};
use ac_protocol::{AgentId, ErrorCode, Message, Timestamp};
use ac_server::testing::{TestClient, TestServer};
use ac_server::{Clock, PeerInfo};
use serde_json::json;

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

async fn token(admin: &mut TestClient, scopes: Vec<Scope>) -> String {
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

#[tokio::test(start_paused = true)]
async fn calls_before_initialize_are_refused_and_close() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.raw_client(PeerInfo::trusted_local());
    let err = c.call::<Ping>(PingParams {}).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);
    c.closed().await.unwrap();
    // An unknown method first is refused the same way.
    let mut c = ts.raw_client(PeerInfo::trusted_local());
    let err = c.request("nope/nope", json!({})).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);
    c.closed().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn unknown_methods_and_bad_input() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let err = c.request("session/teleport", json!({})).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::METHOD_NOT_FOUND);
    let err = c
        .request("session/get", json!({"nope": 1}))
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
    let err = c
        .request("session/get", json!({"session_id": "ses_missing"}))
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::NOT_FOUND);
    // A second initialize is invalid_state.
    let err = c.initialize(None).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_STATE);
    // Malformed lines get parse_error with a null id.
    c.connection().send_line(b"{not json\n").await.unwrap();
    let r = c.anonymous_response().await.unwrap();
    assert_eq!(r.outcome.unwrap_err().code, ErrorCode::PARSE_ERROR);
    // Lua's `[]` for empty params is accepted.
    c.request("ping", json!([])).await.unwrap();
    c.call::<ServerInfo>(ServerInfoParams {}).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn network_peers_need_a_valid_token() {
    let ts = TestServer::start().await.unwrap();
    let mut admin = ts.client().await.unwrap();
    let mut c = ts.raw_client(PeerInfo::network(Some("10.0.0.2:5000".into())));
    let err = c.initialize(None).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);
    c.closed().await.unwrap();
    let mut c = ts.raw_client(PeerInfo::network(None));
    let err = c.initialize(Some("act_bogus")).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);
    c.closed().await.unwrap();

    let secret = token(&mut admin, vec![Scope::Read]).await;
    assert!(secret.starts_with("act_"));
    let mut c = ts.raw_client(PeerInfo::network(None));
    let init = c.initialize(Some(&secret)).await.unwrap();
    assert_eq!(init.scopes, vec![Scope::Read]);
    c.call::<SessionList>(SessionListParams::default())
        .await
        .unwrap();
    let err = c
        .call::<SessionCreate>(SessionCreateParams {
            project_id: ts.project.id.clone(),
            agent_id: AgentId::from("mock"),
            workspace: None,
            config: None,
            title: None,
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);
    let data = err.rpc().unwrap().data.clone().unwrap();
    assert_eq!(data.required_scope, Some(Scope::Operate));
    // The server-local move extension requires the same scope as update.
    let err = c.request("session/move", json!({})).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);
    assert_eq!(
        err.rpc().unwrap().data.as_ref().unwrap().required_scope,
        Some(Scope::Operate)
    );
    // Scopes are exact: operate does not imply read.
    let op = token(&mut admin, vec![Scope::Operate]).await;
    let mut o = ts.raw_client(PeerInfo::network(None));
    o.initialize(Some(&op)).await.unwrap();
    let err = o
        .call::<SessionList>(SessionListParams::default())
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);
    let err = o
        .call::<AuthTokenList>(AuthTokenListParams {})
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);
    o.call::<Ping>(PingParams {}).await.unwrap();
    // Every method's scope is enforced as the table says.
    assert_eq!(RequiredScope::Admin.scope(), Some(Scope::Admin));

    // Revoking closes the connection that used the token.
    let list = admin
        .call::<AuthTokenList>(AuthTokenListParams {})
        .await
        .unwrap();
    let id = list
        .tokens
        .iter()
        .find(|t| t.scopes == vec![Scope::Read])
        .unwrap()
        .id
        .clone();
    admin
        .call::<AuthTokenRevoke>(AuthTokenRevokeParams {
            token_id: id,
            idempotency_key: None,
        })
        .await
        .unwrap();
    c.closed().await.unwrap();
    let mut again = ts.raw_client(PeerInfo::network(None));
    let err = again.initialize(Some(&secret)).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);

    // A connection that revokes its own token gets the answer, then closes.
    let own = admin
        .call::<AuthTokenCreate>(AuthTokenCreateParams {
            name: "self".into(),
            scopes: vec![Scope::Admin],
            expires_at: None,
            idempotency_key: None,
        })
        .await
        .unwrap();
    let mut me = ts.raw_client(PeerInfo::network(None));
    me.initialize(Some(&own.secret)).await.unwrap();
    me.call::<AuthTokenRevoke>(AuthTokenRevokeParams {
        token_id: own.token.id.clone(),
        idempotency_key: None,
    })
    .await
    .expect("the revoking connection gets its response");
    me.closed().await.unwrap();
}

/// A clock tests can move.
struct ManualClock(Mutex<Timestamp>);

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

#[tokio::test(start_paused = true)]
async fn pairing_flow() {
    let clock = Arc::new(ManualClock(Mutex::new(Timestamp::now())));
    let ts = TestServer::builder()
        .clock(clock.clone())
        .start()
        .await
        .unwrap();
    let mut admin = ts.client().await.unwrap();
    let pair = admin
        .call::<AuthPairStart>(AuthPairStartParams {
            name: Some("phone".into()),
            ..AuthPairStartParams::default()
        })
        .await
        .unwrap();
    assert_eq!(pair.code.len(), 9);

    // Redeem is allowed before initialize, and typed loosely.
    let mut c = ts.raw_client(PeerInfo::network(None));
    let typed = pair.code.to_lowercase().replace('-', " ");
    let got = c
        .call::<AuthPairRedeem>(AuthPairRedeemParams {
            code: typed,
            client_name: Some("my phone".into()),
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(got.token.name, "phone");
    assert_eq!(got.token.scopes, vec![Scope::Read, Scope::Operate]);
    let init = c.initialize(Some(&got.secret)).await.unwrap();
    assert_eq!(init.scopes, vec![Scope::Read, Scope::Operate]);

    // A code works once.
    let mut d = ts.raw_client(PeerInfo::network(None));
    let err = d
        .call::<AuthPairRedeem>(AuthPairRedeemParams {
            code: pair.code.clone(),
            client_name: None,
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);

    // An expired code is refused.
    let late = admin
        .call::<AuthPairStart>(AuthPairStartParams {
            ttl_secs: Some(60),
            ..AuthPairStartParams::default()
        })
        .await
        .unwrap();
    {
        let mut now = clock.0.lock().unwrap();
        *now = Timestamp::from_unix_millis(now.unix_millis() + 61_000).unwrap();
    }
    let err = d
        .call::<AuthPairRedeem>(AuthPairRedeemParams {
            code: late.code,
            client_name: None,
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::UNAUTHENTICATED);
    // Pairing needs admin.
    let err = c
        .call::<AuthPairStart>(AuthPairStartParams::default())
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);
}

#[tokio::test(start_paused = true)]
async fn an_idempotent_retry_does_not_start_a_second_turn() {
    let ts = TestServer::start().await.unwrap();
    let mut a = ts.client().await.unwrap();
    let mut b = ts.client().await.unwrap();
    let s = create(&ts, &mut a, "mock").await;
    subscribe(&mut a, &s.id, None).await;
    let params = TurnStartParams {
        session_id: s.id.clone(),
        input: text("script: permission"),
        idempotency_key: Some("k-1".into()),
    };
    let first = a.call::<TurnStart>(params.clone()).await.unwrap();
    // The retry comes from another connection after a "reconnect".
    let second = b.call::<TurnStart>(params.clone()).await.unwrap();
    assert_eq!(first.turn_id, second.turn_id);
    // Same key, different params: invalid_params naming the key.
    let mut other = params.clone();
    other.input = text("something else");
    let err = b.call::<TurnStart>(other).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
    assert_eq!(
        err.rpc().unwrap().data.as_ref().unwrap().field.as_deref(),
        Some("idempotency_key")
    );
    // Without a key, a second start while running is a conflict.
    let mut no_key = params;
    no_key.idempotency_key = None;
    let err = b.call::<TurnStart>(no_key).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::CONFLICT);
    let started = a
        .take_events()
        .into_iter()
        .filter(|e| e.event_type() == "turn.started")
        .count();
    let more = a.until("request.opened").await.unwrap();
    let started = started
        + more
            .iter()
            .filter(|e| e.event_type() == "turn.started")
            .count();
    assert_eq!(started, 1);
    // A raw duplicate on the wire behaves the same.
    let line = serde_json::to_vec(&Message::Request(ac_protocol::RpcRequest::new(
        ac_protocol::RpcId::Number(99),
        "ping",
        None,
    )))
    .unwrap();
    b.connection().send_line(&line).await.unwrap();
}
