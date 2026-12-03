//! Unix socket transport: round trips, framing errors, socket lifecycle and
//! permissions, half-close.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ac_net::{
    BindError, ConnectError, Connection, RecvError, SendError, TransportKind, UnixListener,
    connect_unix,
};
use ac_protocol::RpcId;
use ac_protocol::framing::FrameError;
use common::*;
use tokio::io::AsyncWriteExt;

async fn pair(listener: &UnixListener) -> (Connection, Connection) {
    let (server, client) = tokio::join!(listener.accept(), connect_unix(listener.path()));
    (server.unwrap(), client.unwrap())
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn round_trips_small_multibyte_and_maximum_messages() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("run/agentcode.sock")).unwrap();
    let (mut server, mut client) = pair(&listener).await;
    assert_eq!(server.peer().transport, TransportKind::Unix);
    assert!(server.peer().trusted_local);
    assert_eq!(server.peer().peer_uid, Some(ac_net::current_uid()));
    assert!(server.peer().remote_addr.is_none());
    round_trip(&mut client, &mut server, &standard_messages()).await;
}

#[tokio::test]
async fn socket_and_directory_permissions() {
    let dir = tempfile::tempdir().unwrap();
    // A directory the listener creates (with its missing parent) is 0700.
    let sock_dir = dir.path().join("run/agentcode");
    let path = sock_dir.join("agentcode.sock");
    let listener = UnixListener::bind(&path).unwrap();
    assert_eq!(mode(&sock_dir), 0o700);
    assert_eq!(mode(&path), 0o600);
    drop(listener);
    assert!(!path.exists(), "socket removed on drop");
}

#[tokio::test]
async fn existing_directory_is_left_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    // Like a home directory: readable by others, writable only by its owner.
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = home.join("agentcode.sock");
    let listener = UnixListener::bind(&path).unwrap();
    assert_eq!(mode(&home), 0o755, "an existing directory is not changed");
    assert_eq!(mode(&path), 0o600);
    drop(listener);
}

#[tokio::test]
async fn existing_directory_writable_by_others_is_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    for loose in [0o775, 0o757, 0o1777] {
        let shared = dir.path().join(format!("shared-{loose:o}"));
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(loose)).unwrap();
        match UnixListener::bind(shared.join("agentcode.sock")) {
            Err(e @ BindError::UnsafeDirectory { .. }) => {
                assert!(e.to_string().contains("write"), "{e}");
            }
            other => panic!("expected UnsafeDirectory for {loose:o}, got {other:?}"),
        }
        let after = std::fs::metadata(&shared).unwrap().permissions().mode() & 0o7777;
        assert_eq!(after, loose, "a refused directory is not changed");
        assert!(!shared.join("agentcode.sock").exists());
    }
}

#[tokio::test]
async fn second_live_server_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.sock");
    let _first = UnixListener::bind(&path).unwrap();
    match UnixListener::bind(&path) {
        Err(BindError::AlreadyRunning { path: p }) => assert_eq!(p, path),
        other => panic!("expected AlreadyRunning, got {other:?}"),
    }
    // The live socket is untouched.
    connect_unix(&path).await.unwrap();
}

#[tokio::test]
async fn live_socket_without_lock_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.sock");
    // A server that does not take the lock (an older build).
    let _other = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(matches!(
        UnixListener::bind(&path),
        Err(BindError::AlreadyRunning { .. })
    ));
    assert!(path.exists());
}

#[tokio::test]
async fn stale_socket_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.sock");
    // Bind and drop a std listener without unlinking: a dead server's socket.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(path.exists());
    assert!(matches!(
        connect_unix(&path).await,
        Err(ConnectError::NotRunning { .. })
    ));
    let listener = UnixListener::bind(&path).unwrap();
    let (mut server, mut client) = pair(&listener).await;
    round_trip(&mut client, &mut server, &[request(1, "ping")]).await;
}

#[tokio::test]
async fn non_socket_at_path_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.sock");
    std::fs::write(&path, b"important").unwrap();
    assert!(matches!(
        UnixListener::bind(&path),
        Err(BindError::NotASocket { .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"important");
}

#[tokio::test]
async fn symlinked_directory_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(matches!(
        UnixListener::bind(link.join("agentcode.sock")),
        Err(BindError::UnsafeDirectory { .. })
    ));
}

#[tokio::test]
async fn client_refuses_world_writable_directory_and_reports_missing_server() {
    let dir = tempfile::tempdir().unwrap();
    let open = dir.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        connect_unix(open.join("agentcode.sock")).await,
        Err(ConnectError::UnsafeDirectory { .. })
    ));
    assert!(matches!(
        connect_unix(dir.path().join("missing/agentcode.sock")).await,
        Err(ConnectError::NotRunning { .. })
    ));
    assert!(matches!(
        connect_unix(dir.path().join("agentcode.sock")).await,
        Err(ConnectError::NotRunning { .. })
    ));
}

#[tokio::test]
async fn malformed_and_oversize_lines_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (server, raw) = tokio::join!(listener.accept(), tokio::net::UnixStream::connect(&path));
    let mut server = server.unwrap();
    let mut raw = raw.unwrap();

    let writer = tokio::spawn(async move {
        raw.write_all(b"this is not json\n").await.unwrap();
        raw.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"a\",\"method\":5}\n")
            .await
            .unwrap();
        raw.write_all(b"\xff\xfe\n").await.unwrap();
        let big = vec![b'x'; ac_protocol::framing::MAX_MESSAGE_BYTES + 10];
        raw.write_all(&big).await.unwrap();
        raw.write_all(b"\n{\"jsonrpc\":\"2.0\",\"method\":\"after\"}\n")
            .await
            .unwrap();
        raw
    });

    match next(&mut server).await {
        Some(Err(RecvError::Malformed {
            error: FrameError::Json(_),
            id: None,
        })) => {}
        other => panic!("unexpected {other:?}"),
    }
    match next(&mut server).await {
        Some(Err(e @ RecvError::Malformed { .. })) => {
            assert!(!e.is_fatal());
            let response = e.to_error_response().unwrap();
            assert_eq!(response.id, Some(RpcId::String("a".into())));
        }
        other => panic!("unexpected {other:?}"),
    }
    match next(&mut server).await {
        Some(Err(RecvError::Malformed {
            error: FrameError::InvalidUtf8,
            ..
        })) => {}
        other => panic!("unexpected {other:?}"),
    }
    match next(&mut server).await {
        Some(Err(RecvError::Malformed {
            error: FrameError::TooLarge { .. },
            ..
        })) => {}
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(next_ok(&mut server).await.method(), Some("after"));
    let raw = writer.await.unwrap();
    drop(raw);
    assert!(next(&mut server).await.is_none(), "stream ends at EOF");
}

#[tokio::test]
async fn oversize_send_is_refused_and_connection_survives() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("agentcode.sock")).unwrap();
    let (mut server, mut client) = pair(&listener).await;
    match client.send(oversize_message()).await {
        Err(SendError::TooLarge { len, max }) => assert!(len > max),
        other => panic!("expected TooLarge, got {other:?}"),
    }
    round_trip(&mut client, &mut server, &[request(2, "still/ok")]).await;
}

#[tokio::test]
async fn half_close_keeps_the_other_direction_open() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("agentcode.sock")).unwrap();
    let (mut server, mut client) = pair(&listener).await;

    client.send(request(1, "last")).await.unwrap();
    client.close().await.unwrap();
    assert_eq!(next_ok(&mut server).await.method(), Some("last"));
    assert!(
        next(&mut server).await.is_none(),
        "server sees end of input"
    );

    // The server can still answer after the client stopped sending.
    server.send(request(2, "reply")).await.unwrap();
    assert_eq!(next_ok(&mut client).await.method(), Some("reply"));
    server.close().await.unwrap();
    assert!(next(&mut client).await.is_none());
}

#[tokio::test]
async fn split_halves_work_from_separate_tasks() {
    use futures::{SinkExt, StreamExt};
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("agentcode.sock")).unwrap();
    let (server, client) = pair(&listener).await;
    let (_, mut server_rx, mut server_tx) = server.split();
    // Echo server.
    tokio::spawn(async move {
        while let Some(Ok(m)) = server_rx.next().await {
            server_tx.send(m).await.unwrap();
        }
        server_tx.close().await.unwrap();
    });
    let (_, mut rx, mut tx) = client.split();
    for i in 0..100 {
        tx.send(request(i, "echo")).await.unwrap();
    }
    tx.close().await.unwrap();
    let mut n = 0;
    while let Some(m) = rx.next().await {
        assert_eq!(m.unwrap(), request(n, "echo"));
        n += 1;
    }
    assert_eq!(n, 100);
}
