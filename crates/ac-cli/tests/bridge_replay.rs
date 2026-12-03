//! The bridge while it replays the editor's `initialize` after a
//! reconnect: it keeps answering the editor, and a refusal that will not
//! heal stops it retrying. A stand-in server on the local socket decides
//! when (and how) to answer. Also: a server the bridge starts logs in the
//! configured data directory.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

/// One accepted connection of the stand-in server.
struct Peer {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Peer {
    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad line {line:?}: {e}"))
    }

    fn write(&mut self, v: &Value) {
        let mut line = serde_json::to_string(v).unwrap();
        line.push('\n');
        self.writer.write_all(line.as_bytes()).unwrap();
        self.writer.flush().unwrap();
    }

    /// Reads an `initialize` request.
    fn initialize(&mut self) -> Value {
        let req = self.read();
        assert_eq!(req["method"], "initialize", "{req}");
        req
    }
}

/// A stand-in server: hands each accepted connection to the test.
fn stand_in(env: &Env) -> mpsc::Receiver<Peer> {
    let sock = env.socket();
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(&sock).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let Ok(s) = s else { break };
            let peer = Peer {
                reader: BufReader::new(s.try_clone().unwrap()),
                writer: s,
            };
            if tx.send(peer).is_err() {
                break;
            }
        }
    });
    rx
}

fn initialized(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": {
        "protocol": 1,
        "server": {"id": "srv_0123456789abcdef0123456789", "name": "stand-in", "version": "0"},
        "scopes": ["read", "operate", "admin"],
        "capabilities": {}
    }})
}

/// Connects, answers the editor's `initialize`, then drops the connection
/// so the bridge reconnects and replays it. Returns the second connection
/// with the replayed `initialize` read.
fn reconnected(b: &mut Bridge, peers: &mpsc::Receiver<Peer>) -> (Peer, Value) {
    b.status("connected");
    let id = 1;
    b.send(&json!({"jsonrpc": "2.0", "id": id, "method": "initialize", "params": init_params()}));
    let mut first = peers.recv_timeout(WAIT).unwrap();
    let init = first.initialize();
    first.write(&initialized(&init["id"]));
    b.until("the answer to initialize", |v| v["id"] == json!(id));
    drop(first);
    b.status("disconnected");
    let mut second = peers.recv_timeout(WAIT).unwrap();
    let replay = second.initialize();
    assert!(
        replay["id"]
            .as_str()
            .is_some_and(|s| s.starts_with("agentcode-bridge/")),
        "{replay}"
    );
    (second, replay)
}

#[test]
fn requests_during_the_replayed_initialize_are_answered_at_once() {
    let mut env = Env::new();
    let peers = stand_in(&env);
    let mut b = env.bridge(&["--no-start"]);
    let (mut second, replay) = reconnected(&mut b, &peers);

    // The stand-in holds the answer back. The editor's request does not
    // wait for it (the bridge waits up to 15s for the answer).
    let started = Instant::now();
    let r = b.request("session/list", json!({}));
    assert_eq!(r["error"]["code"], -32000, "{r}");
    assert!(started.elapsed() < Duration::from_secs(5));

    // Then the answer arrives and the bridge is connected again.
    second.write(&initialized(&replay["id"]));
    b.status("connected");
    b.send(&json!({"jsonrpc": "2.0", "id": 50, "method": "session/list", "params": {}}));
    let fwd = second.read();
    assert_eq!(fwd["method"], "session/list");
    assert_eq!(fwd["id"], 50);
}

#[test]
fn a_lasting_refusal_of_the_replayed_initialize_stops_the_retries() {
    let mut env = Env::new();
    let peers = stand_in(&env);
    let mut b = env.bridge(&["--no-start"]);
    let (mut second, replay) = reconnected(&mut b, &peers);
    second.write(&json!({"jsonrpc": "2.0", "id": replay["id"], "error": {
        "code": -32001, "message": "the token has expired"
    }}));
    let down = b.until("the refusal", |v| {
        v["method"] == "bridge/status"
            && v["params"]["state"] == "disconnected"
            && v["params"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("expired"))
    });
    let message = down["params"]["message"].as_str().unwrap();
    assert!(message.contains("not retrying"), "{message}");

    // Requests get the reason; no further attempt is made.
    let r = b.request("session/list", json!({}));
    assert_eq!(r["error"]["code"], -32000, "{r}");
    assert!(
        r["error"]["message"].as_str().unwrap().contains("expired"),
        "{r}"
    );
    assert!(
        peers.recv_timeout(Duration::from_millis(1500)).is_err(),
        "the bridge connected again"
    );
    let retried = b
        .seen
        .iter()
        .skip_while(|v| **v != down)
        .any(|v| v["method"] == "bridge/status" && v["params"]["state"] == "connecting");
    assert!(!retried, "{:#?}", b.seen);
}

#[test]
fn a_server_the_bridge_starts_logs_in_the_configured_data_directory() {
    let mut env = Env::new();
    let custom = env.root.join("elsewhere");
    std::fs::write(
        env.config.join("agentcode/config.toml"),
        format!(
            "[server]\ntelemetry_endpoint = \"\"\ndata_dir = \"{}\"\n",
            s(&custom)
        ),
    )
    .unwrap();
    let mut b = env.bridge(&[]);
    b.status("connected");
    b.call("initialize", init_params());
    let log = custom.join("server.log");
    assert!(log.is_file(), "no log at {}", log.display());
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("agentcode server ready")
    );
    assert!(!env.data.join("agentcode/server.log").exists());
    assert!(custom.join("agentcode.db").is_file());
}
