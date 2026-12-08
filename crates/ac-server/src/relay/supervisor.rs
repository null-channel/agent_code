//! A machine's connection task: connect, handshake, list, keep reading,
//! and connect again with backoff when the connection is lost, until the
//! machine is removed or the server stops.
//!
//! The task holds only a weak reference to the server, so it ends when the
//! server is dropped; the relay aborts it then too, and dropping the
//! transport stops the `ssh` child's whole process group.

use std::future::Future;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ac_protocol::events::{EventPayload, MachineChangedData};
use ac_protocol::methods::{InitializeResult, names};
use ac_protocol::model::MachineStatus;
use ac_protocol::{ErrorObject, Message};
use futures::stream::BoxStream;
use futures::{Sink, SinkExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::connector::{MachineConnector, MachineTransport, TransportError};
use super::link::{Link, ListKind};
use super::machine::Handle;
use super::reader::{self, Signal};
use crate::server::Shared;

/// How long connecting and the handshake may take.
pub(crate) const HANDSHAKE: Duration = Duration::from_secs(20);
/// The first wait after a failed attempt; it doubles up to [`MAX_DELAY`].
const FIRST_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(60);
/// The page size used to list a machine's sessions.
const SESSION_PAGE: u32 = 500;

fn delay(failures: u32) -> Duration {
    let exp = failures.saturating_sub(1).min(16);
    FIRST_DELAY.saturating_mul(1u32 << exp).min(MAX_DELAY)
}

/// Starts the machine's connection task.
pub(crate) fn spawn(shared: &Arc<Shared>, handle: &Arc<Handle>) {
    let weak = Arc::downgrade(shared);
    let connector = shared.relay.connector();
    let h = handle.clone();
    let task = tokio::spawn(async move { run(weak, h, connector).await });
    if let Some(old) = handle
        .task
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .replace(task)
    {
        old.abort();
    }
}

/// Publishes the machine as it is now.
pub(crate) fn announce(shared: &Shared, handle: &Handle, removed: bool) {
    shared
        .feed
        .publish(EventPayload::MachineChanged(MachineChangedData {
            machine: handle.machine(),
            removed,
        }));
}

fn set_status(weak: &Weak<Shared>, handle: &Handle, status: MachineStatus, detail: Option<String>) {
    let changed = handle.lock().set_status(status, detail);
    if changed && let Some(shared) = weak.upgrade() {
        announce(&shared, handle, false);
    }
}

/// The machine's connection is lost: calls waiting on it fail with
/// `unavailable`, every receiver of its sessions gets `sync.lost`, and its
/// status becomes `connecting`. Its lists stay as last seen.
pub(crate) fn lose(shared: &Shared, handle: &Handle, link: Option<&Link>, why: &str) {
    if let Some(l) = link {
        l.fail_pending();
    }
    let changed = {
        let mut st = handle.lock();
        st.link = None;
        st.lose_receivers(shared.now(), "the machine's connection was lost");
        st.set_status(MachineStatus::Connecting, Some(why.to_owned()))
    };
    if changed {
        announce(shared, handle, false);
    }
}

async fn run(weak: Weak<Shared>, handle: Arc<Handle>, connector: Arc<dyn MachineConnector>) {
    let mut stop = handle.stop.subscribe();
    let mut failures: u32 = 0;
    loop {
        if *stop.borrow() {
            return;
        }
        set_status(&weak, &handle, MachineStatus::Connecting, None);
        match attempt(&weak, &handle, &*connector).await {
            Ok(why) => {
                // It was connected: try again at once.
                failures = 0;
                tracing::info!(machine = %handle.id, why, "lost a machine's connection");
                continue;
            }
            Err(why) => {
                failures = failures.saturating_add(1);
                tracing::debug!(machine = %handle.id, why, "connecting to a machine failed");
                set_status(&weak, &handle, MachineStatus::Disconnected, Some(why));
            }
        }
        tokio::select! {
            () = tokio::time::sleep(delay(failures)) => {}
            () = handle.wake.notified() => {}
            _ = stop.changed() => return,
        }
    }
}

/// One connection, from opening it to losing it. `Ok` with why it ended
/// after it was connected; `Err` with why it never was.
async fn attempt(
    weak: &Weak<Shared>,
    handle: &Arc<Handle>,
    connector: &dyn MachineConnector,
) -> Result<String, String> {
    let Some(target) = handle.machine().target.ssh else {
        return Err("no way to reach this machine is known to this server".to_owned());
    };
    let transport = tokio::time::timeout(HANDSHAKE, connector.connect(&target))
        .await
        .map_err(|_| "connecting took too long".to_owned())??;
    let MachineTransport {
        incoming,
        outgoing,
        stderr,
    } = transport;
    let (tx, rx) = mpsc::unbounded_channel();
    let link = Link::new(handle.id.clone(), tx);
    let writer = tokio::spawn(write(outgoing, rx));
    let _writer = AbortOnDrop(writer);
    let (sig_tx, mut signals) = mpsc::unbounded_channel();
    let reading = reader::read(
        weak.clone(),
        handle.clone(),
        link.clone(),
        incoming as BoxStream<'static, Result<Message, TransportError>>,
        sig_tx,
    );
    tokio::pin!(reading);

    let setup = async {
        let r = tokio::time::timeout(HANDSHAKE, handshake(weak, handle, &link)).await;
        match r {
            Ok(r) => r.map_err(|e| e.message),
            Err(_) => Err("the machine's server did not answer in time".to_owned()),
        }
    };
    let first = while_reading(&mut reading, setup).await;
    let failed = match first {
        Ok(Ok(())) => None,
        Ok(Err(why)) | Err(why) => Some(why),
    };
    if let Some(why) = failed {
        link.close();
        let detail = match &stderr {
            Some(s) => s.last_lines().await.unwrap_or(why),
            None => why,
        };
        return Err(detail);
    }
    connected(weak, handle, &link);

    let why = loop {
        tokio::select! {
            why = &mut reading => break why,
            Some(Signal::Up) = signals.recv() => {
                match while_reading(&mut reading, resync(&link)).await {
                    Ok(Ok(())) => connected(weak, handle, &link),
                    Ok(Err(e)) => tracing::warn!(machine = %handle.id, error = %e.message, "listing a machine again failed"),
                    Err(why) => break why,
                }
            }
        }
    };
    link.close();
    let why = match &stderr {
        Some(s) => s.last_lines().await.unwrap_or(why),
        None => why,
    };
    if let Some(shared) = weak.upgrade() {
        lose(&shared, handle, None, &why);
    }
    Ok(why)
}

/// Runs `fut` while the reader keeps reading. `Err` when the connection
/// ended first.
async fn while_reading<R, T>(
    reading: &mut std::pin::Pin<&mut R>,
    fut: impl Future<Output = T>,
) -> Result<T, String>
where
    R: Future<Output = String>,
{
    tokio::select! {
        why = reading.as_mut() => Err(why),
        t = fut => Ok(t),
    }
}

async fn handshake(weak: &Weak<Shared>, handle: &Handle, link: &Link) -> Result<(), ErrorObject> {
    let v = link
        .call(
            names::INITIALIZE,
            json!({
                "protocol": ac_protocol::PROTOCOL_VERSION,
                "client": {
                    "name": "agentcode.relay",
                    "version": env!("CARGO_PKG_VERSION"),
                    "kind": "other",
                },
            }),
        )
        .await?;
    let init: InitializeResult = serde_json::from_value(v)
        .map_err(|e| ErrorObject::internal(format!("the handshake's answer did not parse: {e}")))?;
    if let Some(shared) = weak.upgrade()
        && init.server.id == shared.config.identity.id
    {
        return Err(ErrorObject::invalid_state(
            "this is this server itself, not another machine",
        ));
    }
    {
        let mut st = handle.lock();
        st.machine.server = Some(init.server);
        st.machine.capabilities = Some(init.capabilities);
    }
    resync(link).await
}

/// Subscribes to the machine's server feed, then lists its projects and
/// sessions (the reader applies each answer in order with the events).
async fn resync(link: &Link) -> Result<(), ErrorObject> {
    link.call(names::SERVER_SUBSCRIBE, json!({})).await?;
    link.sync(ListKind::Projects, names::PROJECT_LIST, json!({}))
        .await?;
    let mut cursor: Option<String> = None;
    let mut first = true;
    loop {
        let mut params = json!({ "include_archived": true, "limit": SESSION_PAGE });
        if let Some(c) = &cursor {
            params["cursor"] = Value::String(c.clone());
        }
        let page = link
            .sync(ListKind::Sessions { first }, names::SESSION_LIST, params)
            .await?;
        first = false;
        cursor = page
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            return Ok(());
        }
    }
}

fn connected(weak: &Weak<Shared>, handle: &Handle, link: &Arc<Link>) {
    handle.lock().link = Some(link.clone());
    set_status(weak, handle, MachineStatus::Connected, None);
}

async fn write(
    mut sink: std::pin::Pin<Box<dyn Sink<Message, Error = TransportError> + Send>>,
    mut rx: mpsc::UnboundedReceiver<Message>,
) {
    while let Some(m) = rx.recv().await {
        if let Err(e) = sink.send(m).await {
            tracing::debug!(error = %e, "writing to a machine failed");
            break;
        }
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
