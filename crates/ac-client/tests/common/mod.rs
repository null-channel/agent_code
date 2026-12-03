//! Shared test helpers: a scripted fake server over the in-memory transport,
//! and builders for protocol values.

#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::time::Duration;

use ac_client::memory::{MemoryTransport, pair};
use ac_client::{Backoff, ClientConfig, Connector};
use ac_protocol::events::Event;
use ac_protocol::jsonrpc::{Message, RpcId, RpcNotification, RpcRequest, RpcResponse};
use ac_protocol::model::{ClientInfo, ClientKind, Item, Request, Session, Turn};
use ac_protocol::sync::{SessionReplay, SessionSnapshot};
use ac_protocol::{ErrorObject, SessionId};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// A connector whose every connection lands in the returned receiver as the
/// server's end.
pub fn connector() -> (impl Connector, mpsc::UnboundedReceiver<MemoryTransport>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let c = move || {
        let tx = tx.clone();
        async move {
            let (client, server) = pair();
            tx.send(server)
                .map_err(|_| std::io::Error::other("fake server gone"))?;
            Ok::<_, std::io::Error>(client)
        }
    };
    (c, rx)
}

/// A client configuration with a token and a backoff without jitter.
pub fn config() -> ClientConfig {
    let mut c = ClientConfig::new(ClientInfo {
        name: "test-client".into(),
        version: "0.0.0".into(),
        kind: ClientKind::Cli,
    })
    .with_token("act_test");
    c.backoff = Backoff {
        jitter: false,
        ..Backoff::default()
    };
    c
}

/// Waits for the client's next connection.
pub async fn accept(rx: &mut mpsc::UnboundedReceiver<MemoryTransport>) -> ServerConn {
    let t = tokio::time::timeout(Duration::from_secs(120), rx.recv())
        .await
        .expect("no connection within 120 s")
        .expect("connector dropped");
    ServerConn { t }
}

/// The server side of one connection.
pub struct ServerConn {
    pub t: MemoryTransport,
}

impl ServerConn {
    /// The next message from the client.
    pub async fn recv(&mut self) -> Message {
        tokio::time::timeout(Duration::from_secs(120), self.t.recv())
            .await
            .expect("no message within 120 s")
            .expect("client closed the connection")
    }

    /// The next request; panics on anything else.
    pub async fn request(&mut self) -> RpcRequest {
        match self.recv().await {
            Message::Request(r) => r,
            other => panic!("expected a request, got {other:?}"),
        }
    }

    /// The next request, which must be `method`.
    pub async fn expect(&mut self, method: &str) -> RpcRequest {
        let r = self.request().await;
        assert_eq!(r.method, method, "unexpected request {r:?}");
        r
    }

    /// True when the client has closed this connection (its stream ended).
    pub async fn closed(&mut self) -> bool {
        tokio::time::timeout(Duration::from_secs(120), self.t.recv())
            .await
            .expect("connection still open after 120 s")
            .is_none()
    }

    pub fn respond(&self, id: &RpcId, result: impl Serialize) {
        let resp = RpcResponse::success(id.clone(), serde_json::to_value(result).unwrap());
        self.t.send_now(Message::Response(resp)).unwrap();
    }

    pub fn respond_err(&self, id: &RpcId, err: ErrorObject) {
        let resp = RpcResponse::error(Some(id.clone()), err);
        self.t.send_now(Message::Response(resp)).unwrap();
    }

    pub fn event(&self, ev: &Event) {
        self.notify("event", serde_json::to_value(ev).unwrap());
    }

    pub fn notify(&self, method: &str, params: Value) {
        let n = RpcNotification::new(method, Some(params));
        self.t.send_now(Message::Notification(n)).unwrap();
    }

    /// Answers `initialize` with protocol 1.
    pub async fn handshake(&mut self) -> RpcRequest {
        let req = self.expect("initialize").await;
        self.respond(&req.id, init_result());
        req
    }

    /// Answers the next `session/subscribe` with `result`; returns its
    /// params.
    pub async fn answer_subscribe(&mut self, result: Value) -> Value {
        let req = self.expect("session/subscribe").await;
        self.respond(&req.id, result);
        req.params.unwrap_or(Value::Null)
    }

    /// Drops the connection.
    pub fn drop_connection(mut self) {
        self.t.close();
    }
}

pub fn init_result() -> Value {
    json!({
        "protocol": 1,
        "server": {"id": "srv_0123456789abcdef", "name": "test", "version": "0.0.0"},
        "scopes": ["read", "operate"],
        "capabilities": {"workspace": {"checkpoints": true, "worktrees": false}},
    })
}

// --- Builders -------------------------------------------------------------

pub fn ts(ms: i64) -> String {
    ac_protocol::Timestamp::from_unix_millis(1_800_000_000_000 + ms)
        .unwrap()
        .to_string()
}

pub fn session_json(id: &SessionId) -> Value {
    json!({
        "id": id, "project_id": "prj_0123456789abcdef", "agent_id": "mock",
        "status": "idle", "workspace": {"mode": "in_place", "path": "/tmp/p"},
        "last_seq": 0, "created_at": ts(0), "updated_at": ts(0),
    })
}

pub fn session(id: &SessionId) -> Session {
    serde_json::from_value(session_json(id)).unwrap()
}

pub fn turn(sid: &SessionId, id: &str, index: u32, status: &str) -> Turn {
    let mut v = json!({
        "id": id, "session_id": sid, "index": index, "status": status,
        "started_at": ts(i64::from(index) * 1000),
    });
    if status != "running" {
        v["stop_reason"] = json!("end_turn");
        v["completed_at"] = json!(ts(i64::from(index) * 1000 + 999));
    }
    serde_json::from_value(v).unwrap()
}

/// An agent message.
pub fn message(id: &str, turn: &str, text: &str, status: &str, at: i64) -> Item {
    serde_json::from_value(json!({
        "id": id, "turn_id": turn, "kind": "agent_message", "text": text,
        "status": status, "created_at": ts(at),
    }))
    .unwrap()
}

/// An item of a kind this version does not know.
pub fn unknown_item(id: &str, turn: &str, status: &str, at: i64) -> Item {
    serde_json::from_value(json!({
        "id": id, "turn_id": turn, "kind": "hologram", "frames": 3,
        "status": status, "created_at": ts(at),
    }))
    .unwrap()
}

pub fn permission(id: &str, sid: &SessionId, turn: &str, status: &str) -> Request {
    let mut v = json!({
        "id": id, "session_id": sid, "turn_id": turn, "kind": "permission",
        "liveness": "live", "status": status, "created_at": ts(0),
        "permission": {"title": "Run it", "options": [{"id": "o1", "label": "Allow", "kind": "allow_once"}]},
    });
    if status == "resolved" {
        v["resolution"] = json!({"type": "option", "option_id": "o1"});
    }
    serde_json::from_value(v).unwrap()
}

/// A session event; `seq` `None` for an ephemeral one.
pub fn ev(sid: &SessionId, seq: Option<u64>, kind: &str, data: Value) -> Event {
    let mut v =
        json!({"scope": "session", "session_id": sid, "ts": ts(0), "type": kind, "data": data});
    if let Some(seq) = seq {
        v["seq"] = json!(seq);
    }
    serde_json::from_value(v).unwrap()
}

pub fn snapshot_json(s: &SessionSnapshot) -> Value {
    let mut v = serde_json::to_value(s).unwrap();
    v["mode"] = json!("snapshot");
    v
}

pub fn replay_json(r: &SessionReplay) -> Value {
    let mut v = serde_json::to_value(r).unwrap();
    v["mode"] = json!("replay");
    v
}

/// An empty snapshot of a new session at `last_seq`.
pub fn empty_snapshot(sid: &SessionId, last_seq: u64) -> Value {
    let mut session = session_json(sid);
    session["last_seq"] = json!(last_seq);
    json!({
        "mode": "snapshot", "session": session, "turns": [], "items": [],
        "requests": [], "in_flight": [], "last_seq": last_seq, "has_older": false,
    })
}

pub fn replay(events: &[Event], in_flight: &[Item], last_seq: u64) -> Value {
    json!({"mode": "replay", "events": events, "in_flight": in_flight, "last_seq": last_seq})
}

pub fn sid() -> SessionId {
    SessionId::generate()
}
