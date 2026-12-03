use serde_json::json;

use super::*;

#[test]
fn targets_parse_from_the_web_view() {
    let local: Target = serde_json::from_value(json!({ "kind": "local" })).unwrap();
    assert_eq!(local, Target::Local {});
    let ssh: Target = serde_json::from_value(json!({ "kind": "ssh", "host": "me@lab" })).unwrap();
    assert_eq!(
        ssh,
        Target::Ssh {
            host: "me@lab".into()
        }
    );
    let ws: Target =
        serde_json::from_value(json!({ "kind": "web_socket", "url": "wss://lab/ws" })).unwrap();
    assert_eq!(
        ws,
        Target::WebSocket {
            url: "wss://lab/ws".into()
        }
    );
    // Anything else is refused: no other kinds, no extra fields.
    for bad in [
        json!({ "kind": "ws", "url": "ws://x" }),
        json!({ "kind": "web_socket" }),
        json!({ "kind": "web_socket", "url": "ws://x", "token": "t" }),
        json!({ "kind": "ssh" }),
        json!({ "kind": "ssh", "host": "lab", "program": "sh" }),
        json!({ "kind": "local", "socket": "/tmp/x" }),
    ] {
        assert!(
            serde_json::from_value::<Target>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn ssh_hosts_are_checked() {
    for ok in ["lab", "me@lab.example", "lab-2", "[::1]", "devbox_alias"] {
        assert!(check_ssh_host(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "-oProxyCommand=sh",
        "lab host",
        "lab\n",
        "a\tb",
        "ssh://lab",
        "a/b",
    ] {
        assert!(check_ssh_host(bad).is_err(), "{bad:?}");
    }
    assert!(check_ssh_host(&"a".repeat(300)).is_err());
}

#[test]
fn web_socket_addresses_are_checked() {
    for ok in [
        "ws://127.0.0.1:7433/ws",
        "wss://devbox.example/ws",
        "wss://[::1]:7433/ws",
        "ws://lab/",
    ] {
        assert!(check_ws_url(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "http://lab/ws",
        "file:///tmp/sock",
        "ws://user:pw@lab/ws",
        "ws://user@lab/ws",
        "ws://lab/ws?token=x",
        "ws://lab/ws#x",
        "ws://lab/w s",
        "ws://lab/ws\n",
        "ws://",
        "ssh://lab",
    ] {
        assert!(check_ws_url(bad).is_err(), "{bad:?}");
    }
    assert!(check_ws_url(&format!("ws://lab/{}", "a".repeat(5000))).is_err());
}

#[tokio::test]
async fn a_refused_web_socket_address_is_never_dialled() {
    let local = crate::local::LocalServer::from_env(None);
    let log = std::env::temp_dir().join("agentcode-desktop-never-written.log");
    let target = Target::WebSocket {
        url: "ws://user:pw@127.0.0.1:9/ws".into(),
    };
    let err = open(&target, &local, &log).await.unwrap_err();
    assert!(matches!(err, OpenError::BadUrl(_)), "{err}");
}

#[test]
fn the_ssh_log_tail_is_what_this_connection_added() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("ssh.log");
    std::fs::write(&log, "old: earlier failure\n").unwrap();
    let from = log_len(&log);
    assert_eq!(stderr_tail(&log, from), None);
    std::fs::write(
        &log,
        "old: earlier failure\nme@lab: Permission denied (publickey).\n\n",
    )
    .unwrap();
    assert_eq!(
        stderr_tail(&log, from).as_deref(),
        Some("me@lab: Permission denied (publickey).")
    );
    assert_eq!(log_len(&dir.path().join("missing")), 0);
}

#[tokio::test]
async fn a_bad_ssh_host_is_refused_before_anything_runs() {
    let dir = tempfile::tempdir().unwrap();
    let local = crate::local::LocalServer::from_env(None);
    let target = Target::Ssh {
        host: "-oProxyCommand=touch /tmp/x".into(),
    };
    let err = open(&target, &local, &dir.path().join("ssh.log"))
        .await
        .unwrap_err();
    assert!(matches!(err, OpenError::BadHost(_)), "{err:?}");
    assert!(!dir.path().join("ssh.log").exists());
}

#[tokio::test]
async fn a_web_socket_server_is_reached_through_the_shell() {
    use ac_protocol::jsonrpc::{Message, RpcNotification};
    use futures::StreamExt;

    let config = ac_net::WsServerConfig::new("127.0.0.1:0".parse().unwrap());
    let mut listener = ac_net::WsListener::bind(config).await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr());
    let server = tokio::spawn(async move {
        let mut conn = listener.accept().await.unwrap();
        let first = conn.next().await.unwrap().unwrap();
        conn.send(Message::Notification(RpcNotification::new(
            "test/hello",
            Some(json!({ "n": 1 })),
        )))
        .await
        .unwrap();
        first
    });
    let dir = tempfile::tempdir().unwrap();
    let local = crate::local::LocalServer::from_env(None);
    let mut conn = open(
        &Target::WebSocket { url },
        &local,
        &dir.path().join("ssh.log"),
    )
    .await
    .unwrap();
    conn.send(Message::Notification(RpcNotification::new(
        "test/ping",
        None,
    )))
    .await
    .unwrap();
    let reply = conn.next().await.unwrap().unwrap();
    assert!(matches!(&reply, Message::Notification(n) if n.method == "test/hello"));
    let first = server.await.unwrap();
    assert!(matches!(&first, Message::Notification(n) if n.method == "test/ping"));
}

#[tokio::test]
async fn an_unreachable_web_socket_server_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let local = crate::local::LocalServer::from_env(None);
    // Port 9 on loopback: nothing listens.
    let target = Target::WebSocket {
        url: "ws://127.0.0.1:9/ws".into(),
    };
    let err = open(&target, &local, &dir.path().join("ssh.log"))
        .await
        .unwrap_err();
    assert!(matches!(err, OpenError::WebSocket(_)), "{err}");
}
