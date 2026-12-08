//! [`MemoryMachines`]: a machine connector that joins in-process servers,
//! so one test server can relay another without `ssh` or a socket.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::bridge::{BRIDGE_STATUS_METHOD, BridgeState, BridgeStatusParams};
use ac_protocol::model::SshTarget;
use ac_protocol::{Message, RpcId, RpcNotification, RpcRequest};
use futures::channel::mpsc;
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};

use crate::conn::PeerInfo;
use crate::relay::{MachineConnector, MachineTransport};
use crate::server::Server;

enum Cmd {
    /// Ends the connection, as a dropped `ssh` would.
    Cut,
    /// What the stdio bridge does when it loses its server and gets it
    /// back: `bridge/status disconnected`, a new connection, the client's
    /// `initialize` repeated (its answer swallowed), `connected`.
    Blip,
}

#[derive(Default)]
struct Inner {
    servers: HashMap<String, Server>,
    down: HashSet<String>,
    links: HashMap<String, Vec<mpsc::UnboundedSender<Cmd>>>,
    attempts: HashMap<String, usize>,
}

/// Hosts served by in-process servers. Cheap to clone; every clone is the
/// same set of hosts.
#[derive(Clone, Default)]
pub struct MemoryMachines {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for MemoryMachines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemoryMachines")
    }
}

impl MemoryMachines {
    /// No hosts yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `host` reaches `server` from now on.
    pub fn serve(&self, host: &str, server: &Server) {
        self.lock().servers.insert(host.to_owned(), server.clone());
    }

    /// While `down`, connecting to `host` fails as `ssh` would.
    pub fn set_down(&self, host: &str, down: bool) {
        let mut inner = self.lock();
        if down {
            inner.down.insert(host.to_owned());
        } else {
            inner.down.remove(host);
        }
    }

    /// Ends every open connection to `host`.
    pub fn cut(&self, host: &str) {
        self.command(host, || Cmd::Cut);
    }

    /// Plays the stdio bridge losing `host`'s server and reaching it again
    /// on every open connection to it.
    pub fn bridge_blip(&self, host: &str) {
        self.command(host, || Cmd::Blip);
    }

    /// How many times a connection to `host` was asked for.
    pub fn attempts(&self, host: &str) -> usize {
        self.lock().attempts.get(host).copied().unwrap_or(0)
    }

    fn command(&self, host: &str, cmd: impl Fn() -> Cmd) {
        let mut inner = self.lock();
        if let Some(links) = inner.links.get_mut(host) {
            links.retain(|l| l.unbounded_send(cmd()).is_ok());
        }
    }
}

impl MachineConnector for MemoryMachines {
    fn connect(&self, target: &SshTarget) -> BoxFuture<'static, Result<MachineTransport, String>> {
        let host = target.host.clone();
        let mut inner = self.lock();
        *inner.attempts.entry(host.clone()).or_default() += 1;
        let server = inner
            .servers
            .get(&host)
            .filter(|_| !inner.down.contains(&host))
            .cloned();
        let Some(server) = server else {
            return async move {
                Err(format!(
                    "ssh: connect to host {host} port 22: Connection refused"
                ))
            }
            .boxed();
        };
        let (to_far, from_near) = mpsc::unbounded::<Message>();
        let (to_near, from_far) = mpsc::unbounded::<Message>();
        let (cmd_tx, cmds) = mpsc::unbounded();
        inner.links.entry(host).or_default().push(cmd_tx);
        drop(inner);
        tokio::spawn(pump(server, from_near, to_near, cmds));
        let transport = MachineTransport::from_parts(from_far.map(Ok::<_, Infallible>), to_far);
        async move { Ok(transport) }.boxed()
    }
}

fn status(state: BridgeState) -> Message {
    Message::Notification(RpcNotification::new(
        BRIDGE_STATUS_METHOD,
        serde_json::to_value(BridgeStatusParams {
            state,
            server: None,
            message: Some("the test bridge lost its server".to_owned()),
            attempt: None,
        })
        .ok(),
    ))
}

async fn pump(
    server: Server,
    mut from_near: mpsc::UnboundedReceiver<Message>,
    to_near: mpsc::UnboundedSender<Message>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
) {
    let mut far = server.connect(PeerInfo::trusted_local());
    let mut init: Option<RpcRequest> = None;
    loop {
        tokio::select! {
            m = from_near.next() => {
                let Some(m) = m else { return };
                if let Message::Request(r) = &m && r.method == ac_protocol::methods::names::INITIALIZE {
                    init = Some(r.clone());
                }
                if far.send(m).await.is_err() {
                    return;
                }
            }
            m = far.recv() => {
                let Some(m) = m else { return };
                if to_near.unbounded_send(m).is_err() {
                    return;
                }
            }
            c = cmds.next() => match c {
                None | Some(Cmd::Cut) => return,
                Some(Cmd::Blip) => {
                    let _ = to_near.unbounded_send(status(BridgeState::Disconnected));
                    far.close();
                    far = server.connect(PeerInfo::trusted_local());
                    if let Some(mut r) = init.clone() {
                        let id = RpcId::String("bridge-replay".to_owned());
                        r.id = id.clone();
                        if far.send(Message::Request(r)).await.is_err() {
                            return;
                        }
                        loop {
                            match far.recv().await {
                                Some(Message::Response(resp)) if resp.id.as_ref() == Some(&id) => break,
                                Some(_) => {}
                                None => return,
                            }
                        }
                    }
                    let _ = to_near.unbounded_send(status(BridgeState::Connected));
                }
            }
        }
    }
}
