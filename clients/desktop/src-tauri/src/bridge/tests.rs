use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ac_net::connect_unix;
use serde_json::json;

use super::*;
use crate::test_support::*;

fn request(id: u64, method: &str, params: serde_json::Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

async fn open(
    links: &Arc<Links>,
    socket: &std::path::Path,
) -> (LinkId, tokio::sync::mpsc::UnboundedReceiver<LinkEvent>) {
    let conn = connect_unix(socket).await.unwrap();
    let (sink, rx) = collector();
    (links.attach(conn, sink), rx)
}

#[tokio::test]
async fn carries_messages_both_ways_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut server = fake_server(&socket);
    let links = Links::new();
    let (id, mut events) = open(&links, &socket).await;

    // The server speaks first.
    let hello = message_json(&next_event(&mut events).await);
    assert_eq!(hello["method"], "test/hello");

    // A batch of three goes out in order; each request is answered in order.
    links
        .send(
            id,
            vec![
                request(1, "a", json!({ "i": 1 })),
                json!({ "jsonrpc": "2.0", "method": "note", "params": {} }).to_string(),
                request(2, "b", json!({ "i": 2 })),
            ],
        )
        .await
        .unwrap();
    assert_eq!(server.next_received().await.method(), Some("a"));
    assert_eq!(server.next_received().await.method(), Some("note"));
    assert_eq!(server.next_received().await.method(), Some("b"));
    let r1 = message_json(&next_event(&mut events).await);
    let r2 = message_json(&next_event(&mut events).await);
    assert_eq!(
        r1,
        json!({ "jsonrpc": "2.0", "id": 1, "result": { "echo": { "i": 1 } } })
    );
    assert_eq!(r2["id"], 2);

    // Many single sends keep their order too.
    for i in 0..500u64 {
        links
            .send(id, vec![request(100 + i, "seq", json!({ "i": i }))])
            .await
            .unwrap();
    }
    for i in 0..500u64 {
        let m = message_json(&next_event(&mut events).await);
        assert_eq!(m["id"], 100 + i);
    }
    assert!(links.close(id).await);
}

#[tokio::test]
async fn refuses_what_is_not_json_rpc_and_keeps_going() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut server = fake_server(&socket);
    let links = Links::new();
    let (id, mut events) = open(&links, &socket).await;
    let _hello = next_event(&mut events).await;

    for bad in [
        "not json",
        "[1,2]",
        r#"{"jsonrpc":"2.0"}"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"x"}"#,
    ] {
        let err = links.send(id, vec![bad.to_owned()]).await.unwrap_err();
        assert!(matches!(err, BridgeError::Malformed(_)), "{bad}: {err:?}");
    }
    // A batch with one bad message sends none of it.
    let err = links
        .send(id, vec![request(1, "first", json!({})), "nope".to_owned()])
        .await
        .unwrap_err();
    assert!(matches!(err, BridgeError::Malformed(_)));

    links
        .send(id, vec![request(2, "ok", json!({}))])
        .await
        .unwrap();
    assert_eq!(server.next_received().await.method(), Some("ok"));
    assert_eq!(message_json(&next_event(&mut events).await)["id"], 2);
}

#[tokio::test]
async fn large_messages_pass_and_oversized_ones_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut server = fake_server(&socket);
    let links = Links::new();
    let (id, mut events) = open(&links, &socket).await;
    let _hello = next_event(&mut events).await;

    // 8 MiB of text with characters that need escaping, both ways.
    let big: String = "line \"quoted\" \\ é\n".repeat(8 * 1024 * 1024 / 20);
    links
        .send(id, vec![request(7, "big", json!({ "text": big }))])
        .await
        .unwrap();
    let got = server.next_received().await;
    assert_eq!(got.method(), Some("big"));
    let reply = message_json(&next_event(&mut events).await);
    assert_eq!(reply["result"]["echo"]["text"].as_str(), Some(big.as_str()));

    // Over the protocol's limit: refused before anything is sent.
    let huge = "x".repeat(MAX_MESSAGE_BYTES + 1);
    let err = links
        .send(id, vec![request(8, "huge", json!({ "text": huge }))])
        .await
        .unwrap_err();
    assert!(matches!(err, BridgeError::TooLarge { .. }), "{err:?}");

    // The link still works.
    links
        .send(id, vec![request(9, "after", json!({}))])
        .await
        .unwrap();
    assert_eq!(server.next_received().await.method(), Some("after"));
}

#[tokio::test]
async fn the_server_dying_closes_the_link_once() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut server = fake_server(&socket);
    let links = Links::new();
    let (id, mut events) = open(&links, &socket).await;
    let _hello = next_event(&mut events).await;

    server.kill_next().await;
    match next_event(&mut events).await {
        LinkEvent::Closed { by, reason } => {
            assert_eq!(by, ClosedBy::Remote);
            assert!(!reason.is_empty());
        }
        other => panic!("expected closed, got {other:?}"),
    }
    // Gone: nothing more arrives, sends are refused.
    assert!(links.is_empty());
    assert_eq!(
        links.send(id, vec![request(1, "x", json!({}))]).await,
        Err(BridgeError::NoSuchLink)
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(200), events.recv())
            .await
            .is_err_or_none()
    );
    assert!(!links.close(id).await);
}

#[tokio::test]
async fn reconnecting_is_a_new_link_to_a_restarted_server() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut first = fake_server(&socket);
    let links = Links::new();
    let (_id, mut events) = open(&links, &socket).await;
    let _hello = next_event(&mut events).await;

    // The server goes away entirely.
    first.stop_listening();
    first.kill_next().await;
    assert!(matches!(
        next_event(&mut events).await,
        LinkEvent::Closed { .. }
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(connect_unix(&socket).await.is_err());

    // A new one comes up at the same path; a new link reaches it.
    let mut second = fake_server(&socket);
    let (id2, mut events2) = open(&links, &socket).await;
    assert_eq!(
        message_json(&next_event(&mut events2).await)["method"],
        "test/hello"
    );
    links
        .send(id2, vec![request(1, "again", json!({}))])
        .await
        .unwrap();
    assert_eq!(second.next_received().await.method(), Some("again"));
    assert_eq!(second.accepted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn closing_from_the_web_view_ends_the_server_side_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut server = fake_server(&socket);
    let links = Links::new();
    let (id, mut events) = open(&links, &socket).await;
    let _hello = next_event(&mut events).await;

    links
        .send(id, vec![request(1, "last", json!({}))])
        .await
        .unwrap();
    assert!(links.close(id).await);
    // What was queued before the close still arrives.
    assert_eq!(server.next_received().await.method(), Some("last"));
    assert!(links.is_empty());
    // No Closed event for a close the web view asked for.
    loop {
        match tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
            Ok(Some(LinkEvent::Closed { .. })) => panic!("unexpected closed event"),
            Ok(Some(LinkEvent::Message { .. })) => continue, // the reply may race the close
            Ok(None) | Err(_) => break,
        }
    }
}

#[tokio::test]
async fn a_page_that_stopped_listening_closes_its_links() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let _server = fake_server(&socket);
    let links = Links::new();
    let conn = connect_unix(&socket).await.unwrap();
    // The sink refuses everything: the page is gone.
    let _id = links.attach(conn, |_e: LinkEvent| false);
    for _ in 0..100 {
        if links.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the link stayed open");
}

#[tokio::test]
async fn close_all_closes_everything() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let _server = fake_server(&socket);
    let links = Links::new();
    let (a, _ea) = open(&links, &socket).await;
    let (b, _eb) = open(&links, &socket).await;
    assert_ne!(a, b);
    assert_eq!(links.len(), 2);
    links.close_all();
    assert!(links.is_empty());
    assert_eq!(
        links.send(a, vec![request(1, "x", json!({}))]).await,
        Err(BridgeError::NoSuchLink)
    );
}

#[test]
fn events_serialise_as_the_web_view_expects() {
    let m = serde_json::to_value(LinkEvent::Message { text: "{}".into() }).unwrap();
    assert_eq!(m, json!({ "type": "message", "text": "{}" }));
    let c = serde_json::to_value(LinkEvent::Closed {
        by: ClosedBy::Remote,
        reason: "gone".into(),
    })
    .unwrap();
    assert_eq!(
        c,
        json!({ "type": "closed", "by": "remote", "reason": "gone" })
    );
}

trait ErrOrNone {
    fn is_err_or_none(&self) -> bool;
}

impl<T, E> ErrOrNone for Result<Option<T>, E> {
    fn is_err_or_none(&self) -> bool {
        !matches!(self, Ok(Some(_)))
    }
}
