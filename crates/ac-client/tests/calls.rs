//! Calls, errors, timeouts, cancellation and the handshake, against a
//! scripted fake server under a paused clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_client::memory::MemoryTransport;
use ac_client::{Backoff, CallError, CallOptions, Client, ConnectError, ConnectionStatus};
use ac_protocol::methods::{
    Ping, PingParams, SessionGet, SessionGetParams, SessionList, SessionListParams, TurnStart,
    TurnStartParams,
};
use ac_protocol::{ErrorCode, ErrorObject, Message};
use common::*;
use serde_json::json;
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

fn turn_start(sid: &ac_protocol::SessionId) -> TurnStartParams {
    serde_json::from_value(json!({"session_id": sid, "input": [{"type": "text", "text": "hi"}]}))
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn typed_call_round_trip() {
    let (client, mut server, _conns) = connected().await;
    let (result, ()) = tokio::join!(
        client.call::<SessionList>(SessionListParams {
            limit: Some(5),
            ..SessionListParams::default()
        }),
        async {
            let req = server.expect("session/list").await;
            assert_eq!(req.params, Some(json!({"limit": 5})));
            server.respond(
                &req.id,
                json!({"items": [{
                "id": "ses_a", "project_id": "prj_a", "agent_id": "mock", "status": "idle",
                "workspace": {"mode": "in_place", "path": "/p"},
                "created_at": ts(0), "updated_at": ts(0)}]}),
            );
        }
    );
    let result = result.unwrap();
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].id.as_str(), "ses_a");
    assert!(result.next_cursor.is_none());
}

#[tokio::test(start_paused = true)]
async fn rpc_errors_are_typed() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let (result, ()) = tokio::join!(
        client.call::<SessionGet>(SessionGetParams {
            session_id: sid.clone()
        }),
        async {
            let req = server.expect("session/get").await;
            server.respond_err(&req.id, ErrorObject::not_found(sid.as_str()));
        }
    );
    let err = result.unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::NOT_FOUND));
    let data = err.rpc().unwrap().data.as_ref().unwrap();
    assert_eq!(data.id.as_deref(), Some(sid.as_str()));
}

#[tokio::test(start_paused = true)]
async fn a_result_of_the_wrong_shape_is_a_decode_error() {
    let (client, mut server, _conns) = connected().await;
    let (result, ()) = tokio::join!(
        client.call::<SessionList>(SessionListParams::default()),
        async {
            let req = server.expect("session/list").await;
            server.respond(&req.id, json!({"items": "nope"}));
        }
    );
    assert!(matches!(result, Err(CallError::Decode(_))));
}

#[tokio::test(start_paused = true)]
async fn calls_time_out_and_late_responses_are_ignored() {
    let (client, mut server, _conns) = connected().await;
    let opts = CallOptions {
        timeout: Some(Duration::from_secs(2)),
        ..CallOptions::default()
    };
    let (result, late) = tokio::join!(client.call_with::<Ping>(PingParams {}, opts), async {
        server.expect("ping").await
    });
    assert_eq!(result, Err(CallError::Timeout));
    // A late answer is dropped; the next call is unaffected.
    server.respond(&late.id, json!({}));
    let (result, ()) = tokio::join!(client.call::<Ping>(PingParams {}), async {
        let req = server.expect("ping").await;
        assert_ne!(req.id, late.id);
        server.respond(&req.id, json!({}));
    });
    assert!(result.is_ok());
}

#[tokio::test(start_paused = true)]
async fn dropped_calls_are_cancelled_and_not_retried() {
    let (client, mut server, mut conns) = connected().await;
    // Start a mutating call and abandon it once it has been sent.
    tokio::select! {
        _ = client.call::<TurnStart>(turn_start(&sid())) => panic!("no response was sent"),
        _ = server.expect("turn/start") => {}
    }
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    // Only the new call arrives on the new connection.
    let (result, ()) = tokio::join!(client.call::<Ping>(PingParams {}), async {
        let req = server.expect("ping").await;
        server.respond(&req.id, json!({}));
    });
    assert!(result.is_ok());
}

#[tokio::test(start_paused = true)]
async fn mutating_calls_carry_an_idempotency_key() {
    let (client, mut server, _conns) = connected().await;
    let sid = sid();
    let respond = |server: &ServerConn, req: &ac_protocol::RpcRequest| {
        server.respond(&req.id, json!({"turn_id": "trn_1"}));
    };
    // Generated.
    let (r, key) = tokio::join!(client.call::<TurnStart>(turn_start(&sid)), async {
        let req = server.expect("turn/start").await;
        respond(&server, &req);
        req.params.unwrap()["idempotency_key"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    assert_eq!(r.unwrap().turn_id.as_str(), "trn_1");
    assert!(key.starts_with("ack_"));
    // From the options.
    let opts = CallOptions {
        idempotency_key: Some("mine".into()),
        ..CallOptions::default()
    };
    let (r, ()) = tokio::join!(
        client.call_with::<TurnStart>(turn_start(&sid), opts),
        async {
            let req = server.expect("turn/start").await;
            assert_eq!(req.params.as_ref().unwrap()["idempotency_key"], "mine");
            respond(&server, &req);
        }
    );
    r.unwrap();
    // From the params.
    let mut params = turn_start(&sid);
    params.idempotency_key = Some("in-params".into());
    let (r, ()) = tokio::join!(client.call::<TurnStart>(params), async {
        let req = server.expect("turn/start").await;
        assert_eq!(req.params.as_ref().unwrap()["idempotency_key"], "in-params");
        respond(&server, &req);
    });
    r.unwrap();
    // Raw calls: by the method table; reads get none.
    let (r, ()) = tokio::join!(
        client.call_raw("project/remove", None, CallOptions::default()),
        async {
            let req = server.expect("project/remove").await;
            assert!(req.params.as_ref().unwrap()["idempotency_key"].is_string());
            server.respond(&req.id, json!({}));
        }
    );
    r.unwrap();
    let (r, ()) = tokio::join!(
        client.call_raw("session/list", None, CallOptions::default()),
        async {
            let req = server.expect("session/list").await;
            assert_eq!(req.params, None);
            server.respond(&req.id, json!({"items": []}));
        }
    );
    r.unwrap();
}

#[tokio::test(start_paused = true)]
async fn handshake_sends_token_and_client_info() {
    let (c, mut conns) = connector();
    let (client, (req, _server)) = tokio::join!(Client::connect(config(), c), async {
        let mut s = accept(&mut conns).await;
        (s.handshake().await, s)
    });
    let client = client.unwrap();
    let params = req.params.unwrap();
    assert_eq!(params["token"], "act_test");
    assert_eq!(params["protocol"], 1);
    assert_eq!(params["client"]["name"], "test-client");
    assert_eq!(params["client"]["kind"], "cli");
    let hs = client.handshake().unwrap();
    assert_eq!(hs.connection, 1);
    assert_eq!(hs.initialize.server.name, "test");
    assert!(hs.paired.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_pairing_code_is_redeemed_before_initialize() {
    let (c, mut conns) = connector();
    let mut cfg = config().with_pairing_code("ABCD-1234");
    cfg.token = None;
    let (client, (server, key)) = tokio::join!(Client::connect(cfg, c), async {
        let mut s = accept(&mut conns).await;
        let redeem = s.expect("auth/pair/redeem").await;
        let p = redeem.params.clone().unwrap();
        assert_eq!(p["code"], "ABCD-1234");
        assert_eq!(p["client_name"], "test-client");
        let key = p["idempotency_key"].as_str().unwrap().to_owned();
        s.respond(&redeem.id, json!({
            "token": {"id": "tok_1", "name": "test-client", "scopes": ["read", "operate"], "created_at": ts(0)},
            "secret": "act_paired",
        }));
        let init = s.handshake().await;
        assert_eq!(init.params.unwrap()["token"], "act_paired");
        (s, key)
    });
    let client = client.unwrap();
    assert!(!key.is_empty());
    assert_eq!(client.paired_token().as_deref(), Some("act_paired"));
    assert_eq!(
        client.handshake().unwrap().paired.as_ref().unwrap().secret,
        "act_paired"
    );
    // A reconnect uses the token and does not redeem again.
    server.drop_connection();
    let mut server = accept(&mut conns).await;
    let init = server.handshake().await;
    assert_eq!(init.params.unwrap()["token"], "act_paired");
    let hs = client.wait_connected().await.unwrap();
    assert_eq!(hs.connection, 2);
    assert!(hs.paired.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_rejected_handshake_is_fatal() {
    let (c, mut conns) = connector();
    let (client, ()) = tokio::join!(Client::connect(config(), c), async {
        let mut s = accept(&mut conns).await;
        let req = s.expect("initialize").await;
        s.respond_err(&req.id, ErrorObject::unauthenticated("bad token"));
    });
    match client.unwrap_err() {
        ConnectError::Rejected(e) => assert_eq!(e.code, ErrorCode::UNAUTHENTICATED),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn rejection_after_a_reconnect_stops_the_client() {
    let (client, server, mut conns) = connected().await;
    server.drop_connection();
    let mut s = accept(&mut conns).await;
    let req = s.expect("initialize").await;
    s.respond_err(&req.id, ErrorObject::unauthenticated("token revoked"));
    let err = client.wait_connected().await.unwrap_err();
    assert!(matches!(err, ConnectError::Rejected(_)));
    assert!(client.status().is_stopped());
    let call = client.call::<Ping>(PingParams {}).await;
    assert!(matches!(call, Err(CallError::Closed(_))));
}

#[tokio::test(start_paused = true)]
async fn an_unsupported_protocol_is_fatal() {
    let (c, mut conns) = connector();
    let (client, ()) = tokio::join!(Client::connect(config(), c), async {
        let mut s = accept(&mut conns).await;
        let req = s.expect("initialize").await;
        let mut r = init_result();
        r["protocol"] = json!(7);
        s.respond(&req.id, r);
    });
    assert_eq!(client.unwrap_err(), ConnectError::UnsupportedProtocol(7));
}

#[tokio::test(start_paused = true)]
async fn status_reports_every_transition() {
    let (c, mut conns) = connector();
    let client = Client::start(config(), c);
    let mut status = client.status_watch();
    assert!(matches!(
        *status.borrow(),
        ConnectionStatus::Connecting { attempt: 1 }
    ));
    let server = {
        let mut s = accept(&mut conns).await;
        s.handshake().await;
        s
    };
    status
        .wait_for(ConnectionStatus::is_connected)
        .await
        .unwrap();
    server.drop_connection();
    let s = status
        .wait_for(|s| matches!(s, ConnectionStatus::Disconnected { .. }))
        .await
        .unwrap()
        .clone();
    match s {
        ConnectionStatus::Disconnected { reason, retry_in } => {
            assert_eq!(reason, "connection closed");
            assert_eq!(retry_in, Some(Duration::from_millis(250)));
        }
        _ => unreachable!(),
    }
    let bridge = s_bridge(&client);
    assert_eq!(bridge, "disconnected");
    status
        .wait_for(|s| matches!(s, ConnectionStatus::Connecting { .. }))
        .await
        .unwrap();
    let mut server = accept(&mut conns).await;
    server.handshake().await;
    let hs = client.wait_connected().await.unwrap();
    assert_eq!(hs.connection, 2);
    client.close();
    status.wait_for(ConnectionStatus::is_stopped).await.unwrap();
}

fn s_bridge(client: &Client) -> String {
    let b = client.status().bridge_status(Some("work".into()));
    assert_eq!(b.server.as_deref(), Some("work"));
    b.state.as_str().to_owned()
}

#[tokio::test(start_paused = true)]
async fn calls_made_before_connecting_wait_for_the_connection() {
    let (c, mut conns) = connector();
    let client = Client::start(config(), c);
    let (result, ()) = tokio::join!(client.call::<Ping>(PingParams {}), async {
        let mut s = accept(&mut conns).await;
        s.handshake().await;
        let req = s.expect("ping").await;
        s.respond(&req.id, json!({}));
    });
    assert!(result.is_ok());
}

#[tokio::test(start_paused = true)]
async fn gives_up_after_the_backoff_allows_no_more_attempts() {
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counter = attempts.clone();
    let failing = move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async { Err::<MemoryTransport, _>(std::io::Error::other("refused")) }
    };
    let mut cfg = config();
    cfg.backoff = Backoff {
        jitter: false,
        max_attempts: Some(3),
        ..Backoff::default()
    };
    let client = Client::start(cfg, failing);
    let err = client.wait_connected().await.unwrap_err();
    assert!(
        matches!(err, ConnectError::GaveUp { attempts: 3, .. }),
        "{err:?}"
    );
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 3);
    // `connect` fails on the first failure instead.
    let err = Client::connect(config(), || async {
        Err::<MemoryTransport, _>(std::io::Error::other("refused"))
    })
    .await
    .unwrap_err();
    assert!(matches!(err, ConnectError::Transport(_)), "{err:?}");
}

#[tokio::test(start_paused = true)]
async fn close_fails_outstanding_calls() {
    let (client, mut server, _conns) = connected().await;
    let (result, ()) = tokio::join!(client.call::<Ping>(PingParams {}), async {
        server.expect("ping").await;
        client.close();
    });
    assert!(matches!(result, Err(CallError::Closed(_))));
    assert!(server.closed().await);
}

#[tokio::test(start_paused = true)]
async fn server_requests_get_method_not_found() {
    let (_client, mut server, _conns) = connected().await;
    let req = ac_protocol::RpcRequest::new(9.into(), "editor/context", None);
    server.t.send_now(Message::Request(req)).unwrap();
    match server.recv().await {
        Message::Response(r) => {
            assert_eq!(r.id, Some(9.into()));
            assert_eq!(r.outcome.unwrap_err().code, ErrorCode::METHOD_NOT_FOUND);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn keepalive_detects_a_silent_server() {
    let (c, mut conns) = connector();
    let mut cfg = config();
    cfg.keepalive = Some(Duration::from_secs(10));
    let (client, mut server) = tokio::join!(Client::connect(cfg, c), async {
        let mut s = accept(&mut conns).await;
        s.handshake().await;
        s
    });
    let client = client.unwrap();
    // The first ping is answered, the second is not.
    let ping = server.expect("ping").await;
    server.respond(&ping.id, json!({}));
    let _ignored = server.expect("ping").await;
    let mut status = client.status_watch();
    let s = status
        .wait_for(|s| matches!(s, ConnectionStatus::Disconnected { .. }))
        .await
        .unwrap()
        .clone();
    assert!(
        matches!(s, ConnectionStatus::Disconnected { ref reason, .. } if reason.contains("keepalive"))
    );
}
