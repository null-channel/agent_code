//! WebSocket transport: round trips, /healthz and fallback, Origin policy,
//! bind policy, TLS and pinning, framing errors, keepalive, close. The
//! limits on unauthenticated peers are in `ws_preauth.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use ac_net::{
    BindError, CertFingerprint, ConnectError, Connection, Keepalive, OriginPolicy, RecvError,
    SendError, TlsClientOptions, TlsError, TlsServerConfig, TransportKind, TrustRoots,
    WsConnectOptions, WsListener, WsServerConfig, connect_ws, generate_self_signed,
};
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use common::*;
use futures::SinkExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

async fn listen(config: WsServerConfig) -> WsListener {
    WsListener::bind(config).await.unwrap()
}

fn plain_url(listener: &WsListener) -> String {
    format!("ws://{}", listener.local_addr())
}

/// Connects and authenticates (see [`authenticate`]).
async fn connect(
    listener: &mut WsListener,
    url: &str,
    options: &WsConnectOptions,
) -> (Connection, Connection) {
    let (client, server) = tokio::join!(connect_ws(url, options), listener.accept());
    let (mut server, mut client) = (server.unwrap(), client.unwrap());
    authenticate(&mut client, &mut server).await;
    (server, client)
}

/// A raw HTTP/1.1 GET; returns the whole response.
async fn http_get(addr: SocketAddr, path: &str, extra: &str) -> String {
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{extra}Connection: close\r\n\r\n");
    tcp.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    tcp.read_to_string(&mut out).await.unwrap();
    out
}

/// A raw tungstenite client with a large incoming limit and no keepalive.
async fn raw_client(addr: SocketAddr) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let config = WebSocketConfig::default()
        .max_message_size(Some(64 << 20))
        .max_frame_size(Some(64 << 20));
    let (ws, _) =
        tokio_tungstenite::client_async_with_config(format!("ws://{addr}/ws"), tcp, Some(config))
            .await
            .unwrap();
    ws
}

#[tokio::test]
async fn plaintext_round_trip_and_peer_facts() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    assert!(!listener.is_tls());
    let url = plain_url(&listener);
    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    let peer = server.peer();
    assert_eq!(peer.transport, TransportKind::WebSocket);
    assert!(peer.remote_addr.unwrap().ip().is_loopback());
    assert_eq!(peer.origin, None);
    assert!(!peer.tls);
    assert!(!peer.trusted_local);
    assert_eq!(client.peer().remote_addr, Some(listener.local_addr()));
    round_trip(&mut client, &mut server, &standard_messages()).await;
}

#[tokio::test]
async fn healthz_returns_only_the_protocol_version() {
    let listener = listen(WsServerConfig::new(loopback())).await;
    let response = http_get(listener.local_addr(), "/healthz", "").await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let body = response.split("\r\n\r\n").nth(1).unwrap();
    assert_eq!(body, r#"{"protocol":1}"#);
}

#[tokio::test]
async fn fallback_serves_other_paths_and_plain_get_on_ws_is_refused() {
    let mut config = WsServerConfig::new(loopback());
    config.fallback = Some(axum::Router::new().fallback(|| async { "the web ui" }));
    let listener = listen(config).await;
    let addr = listener.local_addr();
    let page = http_get(addr, "/index.html", "").await;
    assert!(
        page.starts_with("HTTP/1.1 200") && page.ends_with("the web ui"),
        "{page}"
    );
    assert!(http_get(addr, "/ws", "").await.starts_with("HTTP/1.1 426"));

    let bare = listen(WsServerConfig::new(loopback())).await;
    assert!(
        http_get(bare.local_addr(), "/", "")
            .await
            .starts_with("HTTP/1.1 404")
    );
}

#[tokio::test]
async fn origin_allowlist_is_enforced_on_upgrade() {
    let mut config = WsServerConfig::new(loopback());
    config.origins = OriginPolicy::new().with_extra(["https://devbox.example:7433"]);
    let mut listener = listen(config).await;
    let url = plain_url(&listener);

    for allowed in [
        "http://localhost:5173",
        "tauri://localhost",
        "https://devbox.example:7433",
    ] {
        let options = WsConnectOptions {
            origin: Some(allowed.into()),
            ..Default::default()
        };
        let (mut server, mut client) = connect(&mut listener, &url, &options).await;
        assert_eq!(server.peer().origin.as_deref(), Some(allowed));
        round_trip(&mut client, &mut server, &[request(1, "hi")]).await;
    }

    for refused in [
        "https://evil.example",
        "null",
        "http://localhost.evil.example",
    ] {
        let options = WsConnectOptions {
            origin: Some(refused.into()),
            ..Default::default()
        };
        match connect_ws(&url, &options).await {
            Err(ConnectError::Rejected { status: 403 }) => {}
            other => panic!("{refused}: expected 403, got {other:?}"),
        }
    }
    let raw = http_get(
        listener.local_addr(),
        "/ws",
        "Origin: https://evil.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
    )
    .await;
    assert!(raw.starts_with("HTTP/1.1 403"), "{raw}");
}

#[tokio::test]
async fn plaintext_bind_on_non_loopback_is_refused() {
    let addr: SocketAddr = "0.0.0.0:0".parse().unwrap();
    match WsListener::bind(WsServerConfig::new(addr)).await {
        Err(BindError::PlaintextNonLoopback { addr: a }) => assert_eq!(a, addr),
        other => panic!("expected PlaintextNonLoopback, got {other:?}"),
    }
    let addr6: SocketAddr = "[::]:0".parse().unwrap();
    assert!(matches!(
        WsListener::bind(WsServerConfig::new(addr6)).await,
        Err(BindError::PlaintextNonLoopback { .. })
    ));
}

fn tls_listener_config() -> (WsServerConfig, CertFingerprint, String) {
    let cert = generate_self_signed(&["localhost".into(), "127.0.0.1".into()]).unwrap();
    let tls = TlsServerConfig::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes()).unwrap();
    assert_eq!(tls.fingerprint(), cert.fingerprint);
    let mut config = WsServerConfig::new(loopback());
    config.tls = Some(tls);
    (config, cert.fingerprint, cert.cert_pem)
}

#[tokio::test]
async fn tls_with_pinned_self_signed_certificate() {
    let (config, fingerprint, _) = tls_listener_config();
    let mut listener = listen(config).await;
    assert!(listener.is_tls());
    let url = format!("wss://{}", listener.local_addr());
    let options = WsConnectOptions {
        tls: TlsClientOptions {
            roots: TrustRoots::None,
            pinned_fingerprint: Some(fingerprint),
            ..Default::default()
        },
        ..Default::default()
    };
    let (mut server, mut client) = connect(&mut listener, &url, &options).await;
    assert!(server.peer().tls);
    assert!(client.peer().tls);
    round_trip(&mut client, &mut server, &standard_messages()).await;
}

#[tokio::test]
async fn tls_pin_mismatch_is_a_typed_error() {
    let (config, fingerprint, _) = tls_listener_config();
    let listener = listen(config).await;
    let url = format!("wss://{}", listener.local_addr());
    let wrong = CertFingerprint::of_der(b"some other certificate");
    let options = WsConnectOptions {
        tls: TlsClientOptions {
            pinned_fingerprint: Some(wrong),
            ..Default::default()
        },
        ..Default::default()
    };
    match connect_ws(&url, &options).await {
        Err(ConnectError::PinMismatch { expected, actual }) => {
            assert_eq!(expected, wrong);
            assert_eq!(actual, fingerprint);
        }
        other => panic!("expected PinMismatch, got {other:?}"),
    }
}

#[tokio::test]
async fn tls_with_extra_ca_file_and_unknown_issuer() {
    let (config, _, cert_pem) = tls_listener_config();
    let mut listener = listen(config).await;
    let port = listener.local_addr().port();
    let url = format!("wss://localhost:{port}");

    // Unpinned against the system roots: the self-signed certificate is
    // unknown.
    match connect_ws(&url, &WsConnectOptions::default()).await {
        Err(ConnectError::Tls(TlsError::Handshake(_))) => {}
        Err(ConnectError::Tls(TlsError::NoTrustRoots)) => {} // a machine with no system store
        other => panic!("expected a TLS failure, got {other:?}"),
    }

    // No roots at all is refused before connecting.
    let none = WsConnectOptions {
        tls: TlsClientOptions {
            roots: TrustRoots::None,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(matches!(
        connect_ws(&url, &none).await,
        Err(ConnectError::Tls(TlsError::NoTrustRoots))
    ));

    // Trusting the certificate as a CA works, with host name checking.
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, cert_pem).unwrap();
    let trusted = WsConnectOptions {
        tls: TlsClientOptions {
            roots: TrustRoots::None,
            extra_ca_file: Some(ca),
            ..Default::default()
        },
        ..Default::default()
    };
    let (mut server, mut client) = connect(&mut listener, &url, &trusted).await;
    round_trip(&mut client, &mut server, &[request(1, "ca")]).await;
}

#[tokio::test]
async fn plaintext_client_against_tls_server_fails() {
    let (config, _, _) = tls_listener_config();
    let listener = listen(config).await;
    let options = WsConnectOptions {
        connect_timeout: Duration::from_secs(5),
        ..Default::default()
    };
    assert!(
        connect_ws(&format!("ws://{}", listener.local_addr()), &options)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn invalid_urls_are_typed() {
    for bad in ["http://localhost:1", "not a url", "ws://"] {
        assert!(
            matches!(
                connect_ws(bad, &WsConnectOptions::default()).await,
                Err(ConnectError::InvalidUrl { .. })
            ),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn oversize_messages_are_refused_both_ways() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let url = plain_url(&listener);
    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    match client.send(oversize_message()).await {
        Err(SendError::TooLarge { len, max }) => {
            assert_eq!(len, MAX_MESSAGE_BYTES + 1);
            assert_eq!(max, MAX_MESSAGE_BYTES);
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }
    round_trip(&mut client, &mut server, &[request(1, "still/ok")]).await;

    // A peer that ignores the limit gets the connection closed.
    let addr = listener.local_addr();
    let (raw, server) = tokio::join!(raw_client(addr), listener.accept());
    let mut raw = raw;
    let mut server = server.unwrap();
    raw_authenticate(&mut raw, &mut server).await;
    let text = serde_json::to_string(&oversize_message()).unwrap();
    let _ = raw.send(WsMessage::text(text)).await;
    match next(&mut server).await {
        Some(Err(e @ RecvError::TooLarge { .. })) => assert!(e.is_fatal()),
        other => panic!("expected TooLarge, got {other:?}"),
    }
    assert!(next(&mut server).await.is_none());
}

#[tokio::test]
async fn malformed_and_binary_frames_are_skipped() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let (raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let mut raw = raw;
    let mut server = server.unwrap();
    raw.send(WsMessage::text("{not json")).await.unwrap();
    raw.send(WsMessage::binary(vec![1u8, 2, 3])).await.unwrap();
    raw.send(WsMessage::text(r#"{"jsonrpc":"2.0","id":9,"method":[]}"#))
        .await
        .unwrap();
    raw.send(WsMessage::text(
        "{\n \"jsonrpc\": \"2.0\",\n \"method\": \"pretty\"\n}",
    ))
    .await
    .unwrap();
    assert!(matches!(
        next(&mut server).await,
        Some(Err(RecvError::Malformed { .. }))
    ));
    assert!(matches!(
        next(&mut server).await,
        Some(Err(RecvError::BinaryFrame))
    ));
    match next(&mut server).await {
        Some(Err(e @ RecvError::Malformed { .. })) => {
            assert_eq!(
                e.to_error_response().unwrap().id,
                Some(ac_protocol::RpcId::Number(9))
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(next_ok(&mut server).await.method(), Some("pretty"));
}

#[tokio::test]
async fn keepalive_drops_a_silent_peer_and_keeps_a_live_one() {
    let mut config = WsServerConfig::new(loopback());
    config.keepalive = Some(Keepalive {
        interval: Duration::from_millis(50),
        timeout: Duration::from_millis(300),
    });
    let mut listener = listen(config).await;

    // A live client that sends nothing but answers pings stays connected.
    let url = plain_url(&listener);
    let quiet = WsConnectOptions {
        keepalive: None,
        ..Default::default()
    };
    let (mut server, mut client) = connect(&mut listener, &url, &quiet).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    round_trip(&mut client, &mut server, &[request(1, "alive")]).await;

    // A peer that never reads never answers pings.
    let (_raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let mut server = server.unwrap();
    match next(&mut server).await {
        Some(Err(e @ RecvError::KeepaliveTimeout(_))) => assert!(e.is_fatal()),
        other => panic!("expected KeepaliveTimeout, got {other:?}"),
    }
    assert!(next(&mut server).await.is_none());
}

#[tokio::test]
async fn close_from_either_side_ends_the_peer_stream() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let url = plain_url(&listener);

    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    client.send(request(1, "last")).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), client.close())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next_ok(&mut server).await.method(), Some("last"));
    assert!(next(&mut server).await.is_none());
    assert!(next(&mut client).await.is_none());
    assert!(matches!(
        client.send(request(2, "x")).await,
        Err(SendError::Closed)
    ));

    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    server.close().await.unwrap();
    assert!(next(&mut client).await.is_none());

    // Dropping a connection closes it too.
    let (server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    drop(server);
    assert!(
        next(&mut client).await.is_none_or(|r| r.is_err()),
        "client sees the end"
    );
}

#[tokio::test]
async fn dropping_the_listener_stops_accepting() {
    let listener = listen(WsServerConfig::new(loopback())).await;
    let url = plain_url(&listener);
    drop(listener);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        connect_ws(&url, &WsConnectOptions::default())
            .await
            .is_err()
    );
}

/// A user that sends many messages before reading any must not stall: the
/// pump keeps sending while the incoming queue is full (as a socket would).
#[tokio::test]
async fn sending_does_not_wait_for_the_reader() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let url = plain_url(&listener);
    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    let echo = tokio::spawn(async move {
        while let Some(Ok(m)) = server.recv().await {
            if server.send(m).await.is_err() {
                break;
            }
        }
    });
    const N: i64 = 500;
    tokio::time::timeout(Duration::from_secs(10), async {
        for i in 0..N {
            client.send(request(i, "test/echo")).await.unwrap();
        }
    })
    .await
    .expect("sending stalled because nothing was read");
    for i in 0..N {
        assert_eq!(next_ok(&mut client).await, request(i, "test/echo"));
    }
    client.close().await.unwrap();
    drop(client);
    echo.await.unwrap();
}

/// A reader that falls behind is not mistaken for a silent peer.
#[tokio::test]
async fn keepalive_does_not_drop_a_peer_while_the_reader_is_behind() {
    let mut config = WsServerConfig::new(loopback());
    config.keepalive = Some(Keepalive {
        interval: Duration::from_millis(50),
        timeout: Duration::from_millis(300),
    });
    let mut listener = listen(config).await;
    let url = plain_url(&listener);
    let quiet = WsConnectOptions {
        keepalive: None,
        ..Default::default()
    };
    let (mut server, mut client) = connect(&mut listener, &url, &quiet).await;
    const N: i64 = 200;
    for i in 0..N {
        client.send(request(i, "queued")).await.unwrap();
    }
    // The server's reader does nothing for well over the timeout.
    tokio::time::sleep(Duration::from_millis(900)).await;
    for i in 0..N {
        assert_eq!(next_ok(&mut server).await, request(i, "queued"));
    }
    round_trip(&mut client, &mut server, &[request(N, "alive")]).await;
}

/// A peer that stops reading cannot wedge the connection: a send it never
/// takes ends the connection after the keepalive timeout, and closing
/// finishes.
#[tokio::test]
async fn a_peer_that_stops_reading_is_dropped() {
    let mut config = WsServerConfig::new(loopback());
    config.keepalive = Some(Keepalive {
        interval: Duration::from_millis(50),
        timeout: Duration::from_millis(500),
    });
    let mut listener = listen(config).await;
    let (_raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let (_, mut reader, mut writer) = server.unwrap().split();
    let big = message_of_len(1 << 20);
    let writing = tokio::spawn(async move {
        // Far more than the socket buffers hold.
        for _ in 0..256 {
            if writer.send(big.clone()).await.is_err() {
                break;
            }
        }
        writer.close().await
    });
    let item = tokio::time::timeout(
        Duration::from_secs(10),
        futures::StreamExt::next(&mut reader),
    )
    .await
    .expect("a wedged peer was never dropped");
    match item {
        Some(Err(e @ RecvError::KeepaliveTimeout(_))) => assert!(e.is_fatal()),
        other => panic!("expected KeepaliveTimeout, got {other:?}"),
    }
    tokio::time::timeout(Duration::from_secs(10), writing)
        .await
        .expect("the writer stayed blocked")
        .unwrap()
        .unwrap();
}

/// A zero ping interval is a configuration mistake, not a panic.
#[tokio::test]
async fn zero_keepalive_interval_does_not_kill_the_connection() {
    let mut config = WsServerConfig::new(loopback());
    config.keepalive = Some(Keepalive {
        interval: Duration::ZERO,
        timeout: Duration::from_secs(5),
    });
    let mut listener = listen(config).await;
    let url = plain_url(&listener);
    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    round_trip(&mut client, &mut server, &[request(1, "alive")]).await;
}

/// With keepalive off, a peer that stops reading still cannot block a send
/// or a close forever: the send timeout ends the connection.
#[tokio::test]
async fn send_timeout_applies_without_keepalive() {
    let mut config = WsServerConfig::new(loopback());
    config.keepalive = None;
    config.send_timeout = Duration::from_millis(500);
    let mut listener = listen(config).await;
    let (_raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let (_, mut reader, mut writer) = server.unwrap().split();
    let big = message_of_len(1 << 20);
    let writing = tokio::spawn(async move {
        for _ in 0..256 {
            if writer.send(big.clone()).await.is_err() {
                break;
            }
        }
        writer.close().await
    });
    let item = tokio::time::timeout(
        Duration::from_secs(10),
        futures::StreamExt::next(&mut reader),
    )
    .await
    .expect("a wedged peer was never dropped");
    match item {
        Some(Err(e @ RecvError::SendTimeout(_))) => assert!(e.is_fatal()),
        other => panic!("expected SendTimeout, got {other:?}"),
    }
    tokio::time::timeout(Duration::from_secs(10), writing)
        .await
        .expect("the writer stayed blocked")
        .unwrap()
        .unwrap();
}

/// A completed send only queues; `wait_written` waits for the socket, and
/// fails when the connection ends with messages still unwritten.
#[tokio::test]
async fn wait_written_waits_for_the_socket() {
    let mut config = WsServerConfig::new(loopback());
    config.keepalive = None;
    config.send_timeout = Duration::from_secs(1);
    let mut listener = listen(config).await;
    let url = plain_url(&listener);

    // A reading peer: everything is written.
    let (mut server, mut client) = connect(&mut listener, &url, &WsConnectOptions::default()).await;
    for i in 0..10 {
        server.send(request(i, "written")).await.unwrap();
    }
    tokio::time::timeout(Duration::from_secs(5), server.wait_written())
        .await
        .expect("wait_written hung")
        .unwrap();
    for i in 0..10 {
        assert_eq!(next_ok(&mut client).await, request(i, "written"));
    }

    // A peer that never reads: sends complete (queued), the socket does not
    // take them, and the wait fails once the send timeout ends the
    // connection.
    let (_raw, server) = tokio::join!(raw_client(listener.local_addr()), listener.accept());
    let mut server = server.unwrap();
    let big = message_of_len(1 << 20);
    for _ in 0..30 {
        tokio::time::timeout(Duration::from_secs(5), server.send(big.clone()))
            .await
            .expect("a queued send waited for the socket")
            .unwrap();
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(300), server.wait_written())
            .await
            .is_err(),
        "30 MiB cannot all be written to a peer that does not read"
    );
    let result = tokio::time::timeout(Duration::from_secs(10), server.wait_written())
        .await
        .expect("wait_written hung after the connection ended");
    assert!(matches!(result, Err(SendError::Closed)), "{result:?}");
}

/// Upgrades that would wait for a full accept queue are refused, so
/// unaccepted connections cannot pile up.
#[tokio::test]
async fn upgrade_is_refused_when_the_accept_queue_is_full() {
    let mut listener = listen(WsServerConfig::new(loopback())).await;
    let url = plain_url(&listener);
    let quiet = WsConnectOptions {
        keepalive: None,
        ..Default::default()
    };
    // Fill the queue without accepting.
    let mut waiting = Vec::new();
    let refused = loop {
        match connect_ws(&url, &quiet).await {
            Ok(conn) => waiting.push(conn),
            Err(e) => break e,
        }
        assert!(waiting.len() <= 64, "the accept queue is unbounded");
    };
    assert!(
        matches!(refused, ConnectError::Rejected { status: 503 }),
        "{refused:?}"
    );
    assert!(!waiting.is_empty());
    // Accepting one makes room again.
    let _first = listener.accept().await.unwrap();
    let mut late = connect_ws(&url, &quiet).await.unwrap();
    let mut last = None;
    for _ in 0..waiting.len() {
        last = listener.accept().await;
    }
    let mut server = last.unwrap();
    round_trip(&mut late, &mut server, &[request(1, "late")]).await;
}

/// No more than `max_connections` authenticated connections are served at
/// once: one more that authenticates is closed instead of answered. A slot
/// frees when a WebSocket ends.
#[tokio::test]
async fn connection_cap_is_enforced() {
    let mut config = WsServerConfig::new(loopback());
    config.max_connections = 2;
    let mut listener = listen(config).await;
    let url = plain_url(&listener);
    let quiet = WsConnectOptions {
        keepalive: None,
        connect_timeout: Duration::from_secs(2),
        ..Default::default()
    };
    let (server_a, mut client_a) = connect(&mut listener, &url, &quiet).await;
    let (mut server_b, mut client_b) = connect(&mut listener, &url, &quiet).await;
    let (third, server) = tokio::join!(connect_ws(&url, &quiet), listener.accept());
    let (mut third, mut server) = (third.unwrap(), server.unwrap());
    third.send(request(0, "initialize")).await.unwrap();
    let init = next_ok(&mut server).await;
    let answer = server.send(ok_response(&init)).await;
    assert!(
        matches!(answer, Err(SendError::Closed)),
        "a third connection was served: {answer:?}"
    );
    assert!(next(&mut third).await.is_none_or(|r| r.is_err()));
    // The two connections still work.
    round_trip(&mut client_b, &mut server_b, &[request(1, "alive")]).await;

    // End one; its slot frees once the close handshake is done.
    drop(server_a);
    assert!(next(&mut client_a).await.is_none_or(|r| r.is_err()));
    drop(client_a);
    let mut admitted = None;
    for _ in 0..100 {
        let (client, server) = tokio::join!(connect_ws(&url, &quiet), listener.accept());
        let (mut client, mut server) = (client.unwrap(), server.unwrap());
        client.send(request(0, "initialize")).await.unwrap();
        let init = next_ok(&mut server).await;
        if server.send(ok_response(&init)).await.is_ok() {
            next_ok(&mut client).await;
            admitted = Some((client, server));
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (mut client_c, mut server_c) = admitted.expect("the freed slot was never reused");
    round_trip(&mut client_c, &mut server_c, &[request(2, "third")]).await;
}
