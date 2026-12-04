//! An in-process fake server on a Unix socket, and helpers, for the bridge
//! and local-server tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ac_net::{Connection, UnixListener};
use ac_protocol::jsonrpc::{Message, RpcResponse};
use futures::StreamExt;
use futures::future::BoxFuture;
use serde_json::json;
use tokio::sync::{mpsc, oneshot};

use crate::bridge::LinkEvent;
use crate::local::{LocalError, LocalServer, Started, Starter};
use crate::older::{OlderServer, StopOutcome, Stopper};
use crate::shell_env::{Resolved, ShellEnv};

/// What one fake server saw and how to stop it.
pub struct FakeServer {
    /// Every message any connection received, in order.
    pub received: mpsc::UnboundedReceiver<Message>,
    /// Each accepted connection's "kill" switch: dropping the connection at once.
    pub kills: mpsc::UnboundedReceiver<oneshot::Sender<()>>,
    /// Ends the accept loop and drops the listener (the socket file goes).
    stop: Option<oneshot::Sender<()>>,
    pub accepted: Arc<AtomicUsize>,
}

impl FakeServer {
    /// Stops accepting; open connections stay until killed.
    pub fn stop_listening(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
    }

    /// Kills the next accepted connection (the server "dies" for it).
    pub async fn kill_next(&mut self) {
        let kill = tokio::time::timeout(Duration::from_secs(5), self.kills.recv())
            .await
            .unwrap()
            .unwrap();
        let _ = kill.send(());
    }

    pub async fn next_received(&mut self) -> Message {
        tokio::time::timeout(Duration::from_secs(10), self.received.recv())
            .await
            .expect("the server received nothing in time")
            .expect("the server is gone")
    }
}

/// Binds a fake server at `socket`: it answers every request with
/// `{"echo": <params>}`, records every message, and sends a
/// `test/hello` notification first on each connection.
pub fn fake_server(socket: &Path) -> FakeServer {
    let listener = UnixListener::bind(socket).unwrap();
    serve(listener)
}

pub fn serve(listener: UnixListener) -> FakeServer {
    let (rx_tx, received) = mpsc::unbounded_channel();
    let (kill_tx, kills) = mpsc::unbounded_channel();
    let (stop, mut stopped) = oneshot::channel::<()>();
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                conn = listener.accept() => {
                    let Ok(conn) = conn else { break };
                    count.fetch_add(1, Ordering::SeqCst);
                    let (kill, killed) = oneshot::channel();
                    let _ = kill_tx.send(kill);
                    tokio::spawn(handle(conn, rx_tx.clone(), killed));
                }
            }
        }
        drop(listener);
    });
    FakeServer {
        received,
        kills,
        stop: Some(stop),
        accepted,
    }
}

async fn handle(
    mut conn: Connection,
    seen: mpsc::UnboundedSender<Message>,
    mut killed: oneshot::Receiver<()>,
) {
    let hello = Message::Notification(ac_protocol::jsonrpc::RpcNotification::new(
        "test/hello",
        Some(json!({ "n": 1 })),
    ));
    if conn.send(hello).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            _ = &mut killed => return,
            item = conn.next() => {
                let Some(Ok(m)) = item else { return };
                let reply = match &m {
                    Message::Request(r) => {
                        let params = r.params.clone().unwrap_or(serde_json::Value::Null);
                        Some(RpcResponse::success(r.id.clone(), json!({ "echo": params })))
                    }
                    _ => None,
                };
                let _ = seen.send(m);
                if let Some(reply) = reply
                    && conn.send(Message::Response(reply)).await.is_err()
                {
                    return;
                }
            }
        }
    }
}

/// A sink that collects events.
pub fn collector() -> (
    impl Fn(LinkEvent) -> bool + Send + Sync + 'static,
    mpsc::UnboundedReceiver<LinkEvent>,
) {
    let (tx, rx) = mpsc::unbounded_channel();
    (move |e| tx.send(e).is_ok(), rx)
}

pub async fn next_event(rx: &mut mpsc::UnboundedReceiver<LinkEvent>) -> LinkEvent {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("no event in time")
        .expect("the sink is gone")
}

/// The JSON of a `Message` event.
pub fn message_json(e: &LinkEvent) -> serde_json::Value {
    match e {
        LinkEvent::Message { text } => serde_json::from_str(text).unwrap(),
        other => panic!("expected a message, got {other:?}"),
    }
}

/// A socket path in a fresh private directory.
pub fn socket_in(dir: &Path) -> PathBuf {
    dir.join("run").join("agentcode.sock")
}

/// A starter that binds a fake server (after `delay`) and counts starts.
pub struct FakeStarter {
    pub socket: PathBuf,
    pub delay: Duration,
    pub starts: Arc<AtomicUsize>,
    /// When set, the "process" exits at once instead of binding.
    pub fail: bool,
    /// The servers it started, for the test to stop.
    pub servers: Arc<std::sync::Mutex<Vec<FakeServer>>>,
}

impl FakeStarter {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            delay: Duration::from_millis(100),
            starts: Arc::new(AtomicUsize::new(0)),
            fail: false,
            servers: Arc::default(),
        }
    }
}

struct FakeStarted {
    failed: bool,
}

impl Started for FakeStarted {
    fn exited(&mut self) -> Option<String> {
        self.failed.then(|| "exit status: 3".to_owned())
    }
    fn detach(self: Box<Self>) {}
}

impl Starter for FakeStarter {
    fn start(&self, _env: &Resolved) -> Result<Box<dyn Started>, LocalError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if !self.fail {
            let socket = self.socket.clone();
            let delay = self.delay;
            let servers = Arc::clone(&self.servers);
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                let s = fake_server(&socket);
                servers.lock().unwrap().push(s);
            });
        }
        Ok(Box::new(FakeStarted { failed: self.fail }))
    }
}

/// A local server whose starter is `starter`.
pub fn local_with(socket: PathBuf, log: PathBuf, starter: Arc<dyn Starter>) -> LocalServer {
    LocalServer {
        socket,
        log,
        starter,
        env: ShellEnv::own(),
        start_timeout: Duration::from_secs(5),
        poll: Duration::from_millis(10),
        older: Arc::new(OlderServer::new(Arc::new(NoOlderServer))),
    }
}

/// Finds no older server: the tests of connecting and starting are not
/// about replacing one (see `older/tests.rs`).
pub struct NoOlderServer;

impl Stopper for NoOlderServer {
    fn stop_older(&self, _only_idle: bool) -> BoxFuture<'static, Result<StopOutcome, String>> {
        Box::pin(async {
            Ok(StopOutcome {
                state: "current".to_owned(),
                busy: 0,
            })
        })
    }
}
