//! Helpers shared by the transport tests.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use ac_net::{Connection, RecvError};
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::{Message, RpcId, RpcNotification, RpcRequest};
use serde_json::json;

/// A small request.
pub fn request(id: i64, method: &str) -> Message {
    RpcRequest::new(RpcId::Number(id), method, Some(json!({ "n": id }))).into()
}

/// A notification whose params hold a string of multi-byte characters
/// (2, 3 and 4 bytes in UTF-8) plus a newline and quotes, so escaping is
/// exercised too.
pub fn multibyte(repeat: usize) -> Message {
    let text = "é漢🙂\n\"q\" ".repeat(repeat);
    RpcNotification::new("test/multibyte", Some(json!({ "text": text }))).into()
}

/// A notification whose compact JSON encoding is exactly `len` bytes.
pub fn message_of_len(len: usize) -> Message {
    let empty = RpcNotification::new("test/big", Some(json!({ "s": "" })));
    let overhead = serde_json::to_vec(&empty).unwrap().len();
    let fill = "x".repeat(len - overhead);
    let m: Message = RpcNotification::new("test/big", Some(json!({ "s": fill }))).into();
    assert_eq!(serde_json::to_vec(&m).unwrap().len(), len);
    m
}

/// The largest message allowed.
pub fn max_message() -> Message {
    message_of_len(MAX_MESSAGE_BYTES)
}

/// One message over the limit.
pub fn oversize_message() -> Message {
    message_of_len(MAX_MESSAGE_BYTES + 1)
}

/// Receives the next item with a timeout.
pub async fn next(conn: &mut Connection) -> Option<Result<Message, RecvError>> {
    tokio::time::timeout(Duration::from_secs(20), conn.recv())
        .await
        .expect("timed out waiting for a message")
}

/// Receives the next item and expects a message.
pub async fn next_ok(conn: &mut Connection) -> Message {
    match next(conn).await {
        Some(Ok(m)) => m,
        other => panic!("expected a message, got {other:?}"),
    }
}

/// Sends `messages` from `a` and checks `b` receives them unchanged, then
/// the same the other way.
pub async fn round_trip(a: &mut Connection, b: &mut Connection, messages: &[Message]) {
    for m in messages {
        let (sent, got) = tokio::join!(a.send(m.clone()), next_ok(b));
        sent.unwrap();
        assert_eq!(&got, m);
        let (sent, got) = tokio::join!(b.send(m.clone()), next_ok(a));
        sent.unwrap();
        assert_eq!(&got, m);
    }
}

/// The standard set: small, multi-byte, and exactly at the limit.
pub fn standard_messages() -> Vec<Message> {
    vec![
        request(1, "initialize"),
        multibyte(3),
        multibyte(200_000),
        max_message(),
    ]
}
