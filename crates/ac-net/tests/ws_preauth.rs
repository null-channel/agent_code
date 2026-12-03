//! What a WebSocket peer can do before it authenticates (security review
//! 1, SEC-A-2, SEC-A-3 and SEC-A-5): a small byte allowance, a handshake
//! deadline, a pool of its own that cannot crowd out authenticated
//! clients, and no plaintext when the client configured certificates.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use ac_net::{
    CertFingerprint, ConnectError, Connection, DEFAULT_UNAUTHENTICATED_BYTES, RecvError,
    TlsClientOptions, TrustRoots, WsConnectOptions, WsListener, WsServerConfig, connect_ws,
};
use common::*;
use futures::SinkExt;
use tokio::io::AsyncWriteExt;
use tokio_tungstenite::tungstenite::Message as WsMessage;

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

async fn listen(config: WsServerConfig) -> WsListener {
    WsListener::bind(config).await.unwrap()
}

fn quiet() -> WsConnectOptions {
    WsConnectOptions {
        keepalive: None,
        connect_timeout: Duration::from_secs(5),
        ..Default::default()
    }
}

async fn raw_client(addr: SocketAddr) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (ws, _) = tokio_tungstenite::client_async(format!("ws://{addr}/ws"), tcp)
        .await
        .unwrap();
    ws
}

/// Connects a client and authenticates it.
async fn authed(listener: &mut WsListener) -> (Connection, Connection) {
    let url = format!("ws://{}", listener.local_addr());
    let options = quiet();
    let (client, server) = tokio::join!(connect_ws(&url, &options), listener.accept());
    let (mut client, mut server) = (client.unwrap(), server.unwrap());
    authenticate(&mut client, &mut server).await;
    (client, server)
}

/// SEC-A-3: before `initialize` succeeds, one message larger than the
/// allowance closes the connection; it is never buffered or delivered.
#[tokio::test]
async fn an_unauthenticated_peer_cannot_send_a_large_message() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let (raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let (mut raw, mut server) = (raw, server.unwrap());
    let big = serde_json::to_string(&message_of_len(DEFAULT_UNAUTHENTICATED_BYTES + 1)).unwrap();
    let _ = raw.send(WsMessage::text(big)).await;
    match next(&mut server).await {
        Some(Err(e @ RecvError::TooLarge { max })) => {
            assert_eq!(max, DEFAULT_UNAUTHENTICATED_BYTES);
            assert!(e.is_fatal());
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }
    assert!(next(&mut server).await.is_none());
}

/// SEC-A-3: a frame header that announces more than the allowance closes
/// the connection at the header, not once the allowance's worth of payload
/// has arrived or at the handshake deadline (tungstenite reserves room for
/// the announced payload as soon as it reads the header).
#[tokio::test]
async fn an_unauthenticated_peer_is_closed_at_a_large_frame_header() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let (raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let (mut raw, mut server) = (raw, server.unwrap());
    // A masked text frame announcing 16 MiB - 1, then a few payload bytes.
    let mut frame = vec![0x81, 0x80 | 127];
    frame.extend_from_slice(&((16u64 << 20) - 1).to_be_bytes());
    frame.extend_from_slice(&[0, 0, 0, 0]);
    frame.extend_from_slice(b"{\"jsonrpc\"");
    raw.get_mut().write_all(&frame).await.unwrap();
    let started = Instant::now();
    match tokio::time::timeout(Duration::from_secs(5), next(&mut server)).await {
        Ok(Some(Err(RecvError::TooLarge { max }))) => {
            assert_eq!(max, DEFAULT_UNAUTHENTICATED_BYTES);
        }
        other => panic!("expected TooLarge at the header, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// SEC-A-3: the allowance is for everything sent before authenticating,
/// so many small messages cannot add up to much either.
#[tokio::test]
async fn an_unauthenticated_peer_has_a_byte_allowance_in_total() {
    let mut config = WsServerConfig::new(loopback());
    config.unauthenticated_bytes = 4096;
    let mut listener = listen(config).await;
    let (raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let (mut raw, mut server) = (raw, server.unwrap());
    let small = serde_json::to_string(&message_of_len(1000)).unwrap();
    let sender = tokio::spawn(async move {
        for _ in 0..20 {
            if raw.send(WsMessage::text(small.clone())).await.is_err() {
                break;
            }
        }
        raw
    });
    let mut delivered = 0;
    loop {
        match next(&mut server).await {
            Some(Ok(_)) => delivered += 1,
            Some(Err(RecvError::TooLarge { max: 4096 })) => break,
            other => panic!("expected TooLarge, got {other:?}"),
        }
    }
    assert!(
        delivered <= 4,
        "{delivered} messages of 1000 bytes got through"
    );
    drop(sender.await.unwrap());
}

/// SEC-A-3: once the server has answered `initialize`, full-size messages
/// flow as before.
#[tokio::test]
async fn an_authenticated_peer_may_send_full_size_messages() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let (mut client, mut server) = authed(&mut listener).await;
    round_trip(
        &mut client,
        &mut server,
        &[multibyte(200_000), max_message()],
    )
    .await;
}

/// The allowance lifts only on a successful answer to the peer's own
/// `initialize`: an error answer, or a result for another id, does not.
#[tokio::test]
async fn only_a_successful_answer_to_initialize_lifts_the_limits() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let url = format!("ws://{}", listener.local_addr());
    let options = quiet();
    let (client, server) = tokio::join!(connect_ws(&url, &options), listener.accept());
    let (mut client, mut server) = (client.unwrap(), server.unwrap());
    client.send(request(7, "auth/pair/redeem")).await.unwrap();
    let redeem = next_ok(&mut server).await;
    server.send(ok_response(&redeem)).await.unwrap();
    next_ok(&mut client).await;
    client.send(request(8, "initialize")).await.unwrap();
    let init = next_ok(&mut server).await;
    let ac_protocol::Message::Request(r) = &init else {
        panic!()
    };
    let refused = ac_protocol::RpcResponse::error(
        Some(r.id.clone()),
        ac_protocol::ErrorObject::unauthenticated("unknown token"),
    );
    server.send(refused.into()).await.unwrap();
    next_ok(&mut client).await;
    let _ = client
        .send(message_of_len(DEFAULT_UNAUTHENTICATED_BYTES + 1))
        .await;
    assert!(matches!(
        next(&mut server).await,
        Some(Err(RecvError::TooLarge { .. }))
    ));
}

/// SEC-A-2: a peer that has not authenticated by the deadline is closed,
/// even though it answers pings; an authenticated one stays.
#[tokio::test]
async fn an_unauthenticated_peer_is_closed_at_the_handshake_deadline() {
    let mut config = WsServerConfig::new(loopback());
    config.handshake_timeout = Duration::from_millis(500);
    let mut listener = listen(config).await;
    let (mut client, mut server) = authed(&mut listener).await;
    let url = format!("ws://{}", listener.local_addr());
    // A client with keepalive on: it answers pings and pings the server.
    let lively = WsConnectOptions {
        keepalive: Some(ac_net::Keepalive {
            interval: Duration::from_millis(50),
            timeout: Duration::from_secs(5),
        }),
        ..quiet()
    };
    let (idle, idle_server) = tokio::join!(connect_ws(&url, &lively), listener.accept());
    let (_idle, mut idle_server) = (idle.unwrap(), idle_server.unwrap());
    let started = Instant::now();
    match next(&mut idle_server).await {
        Some(Err(RecvError::Io(e))) => assert_eq!(e.kind(), std::io::ErrorKind::TimedOut),
        other => panic!("expected a timeout, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(next(&mut idle_server).await.is_none());
    tokio::time::sleep(Duration::from_millis(300)).await;
    round_trip(&mut client, &mut server, &[request(1, "still here")]).await;
}

/// SEC-A-2: peers that never authenticate cannot hold every place: with
/// the unauthenticated pool full of idle WebSockets and stalled TCP
/// connections, a client with a token still gets in, and authenticated
/// clients never count against that pool.
#[tokio::test]
async fn unauthenticated_peers_cannot_lock_out_a_client_with_a_token() {
    let mut config = WsServerConfig::new(loopback());
    config.max_unauthenticated = 4;
    config.max_connections = 4;
    config.keepalive = None;
    let mut listener = listen(config).await;
    let addr = listener.local_addr();

    // Two authenticated clients first: they do not use the pending pool.
    let (mut a, mut a_server) = authed(&mut listener).await;
    let (_b, _b_server) = authed(&mut listener).await;

    // The attacker: idle upgraded WebSockets and TCP connections that
    // never finish their HTTP request, more than the pool holds.
    let mut idle = Vec::new();
    for _ in 0..3 {
        let (raw, server) = tokio::join!(raw_client(addr), listener.accept());
        idle.push((raw, server.unwrap()));
    }
    let mut stalled = Vec::new();
    for _ in 0..6 {
        let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        tcp.write_all(b"GET /ws HTTP/1.1\r\n").await.unwrap();
        stalled.push(tcp);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;

    // A client with a token still connects and authenticates.
    let (mut c, mut c_server) = authed(&mut listener).await;
    round_trip(&mut c, &mut c_server, &[request(1, "in")]).await;
    round_trip(&mut a, &mut a_server, &[request(2, "still in")]).await;

    // The idle WebSockets were closed to make room.
    for (_, server) in &mut idle {
        assert!(next(server).await.is_none_or(|r| r.is_err()));
    }
}

/// SEC-A-5: a pin, a CA file or "no system roots" means TLS was meant; a
/// ws:// URL with any of them is refused before connecting, so the token
/// never goes out in plaintext.
#[tokio::test]
async fn certificate_settings_with_a_plaintext_url_are_refused() {
    // Something listens, so a plaintext connection would succeed.
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let url = format!("ws://{}", listener.local_addr());
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, "not used").unwrap();
    let settings = [
        TlsClientOptions {
            pinned_fingerprint: Some(CertFingerprint::of_der(b"cert")),
            ..Default::default()
        },
        TlsClientOptions {
            extra_ca_file: Some(ca),
            ..Default::default()
        },
        TlsClientOptions {
            roots: TrustRoots::None,
            ..Default::default()
        },
    ];
    for tls in settings {
        let options = WsConnectOptions { tls, ..quiet() };
        match connect_ws(&url, &options).await {
            Err(ConnectError::InvalidUrl { reason, .. }) => {
                assert!(reason.contains("wss://"), "{reason}");
            }
            other => panic!("expected InvalidUrl, got {other:?}"),
        }
    }
    // Default settings over ws:// still work (loopback development).
    let options = quiet();
    let (client, server) = tokio::join!(connect_ws(&url, &options), listener.accept());
    assert!(client.is_ok() && server.is_some());
}
