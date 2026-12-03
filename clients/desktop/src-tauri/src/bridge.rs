//! The message bridge: JSON-RPC between the web view and a server the web
//! view cannot reach itself (the local Unix socket, ssh).
//!
//! Each connection the web view opens is a *link*. Messages from the server
//! go to the web view as [`LinkEvent::Message`], one JSON-RPC message per
//! event, in order; when the server side ends, one [`LinkEvent::Closed`]
//! follows and the link is gone. Messages from the web view arrive in
//! batches through [`Links::send`], are checked (JSON-RPC, size limit) and
//! written in order.
//!
//! A link is never reopened. Reconnecting is the web view's job: its client
//! opens a new link with the same target, which for the local server starts
//! the server again when it has died (see `local.rs`).
//!
//! This module knows nothing about Tauri: events go to an [`EventSink`], which
//! the shell implements with a Tauri channel and the tests with a queue.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ac_net::Connection;
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::jsonrpc::Message;
use futures::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::sync::mpsc;

/// A link's id, unique for the life of the app.
pub type LinkId = u64;

/// How many batches may wait for the writer before `send` waits.
const OUTGOING_BATCHES: usize = 64;

/// Who ended a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosedBy {
    /// The web view closed it.
    Local,
    /// The server, the network or the child process ended it.
    Remote,
}

/// What the web view receives on a link's channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LinkEvent {
    /// One JSON-RPC message from the server, as JSON text.
    Message { text: String },
    /// The link ended; always the last event.
    Closed { by: ClosedBy, reason: String },
}

/// Where a link's events go. Returns false when nobody listens any more
/// (the page was reloaded); the link is then closed.
pub trait EventSink: Send + Sync + 'static {
    fn deliver(&self, event: LinkEvent) -> bool;
}

impl<F> EventSink for F
where
    F: Fn(LinkEvent) -> bool + Send + Sync + 'static,
{
    fn deliver(&self, event: LinkEvent) -> bool {
        self(event)
    }
}

/// Why a send was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BridgeError {
    #[error("no such connection")]
    NoSuchLink,
    #[error("the connection is closed")]
    Closed,
    #[error("not a JSON-RPC message: {0}")]
    Malformed(String),
    #[error("the message is {len} bytes, over the {max} byte limit")]
    TooLarge { len: usize, max: usize },
}

enum Outgoing {
    Batch(Vec<Message>),
    Close,
}

struct Link {
    outgoing: mpsc::Sender<Outgoing>,
    /// Set once a `Closed` event was delivered (or the web view closed it).
    finished: Arc<AtomicBool>,
    reader: tokio::task::AbortHandle,
}

/// Every open link.
#[derive(Default)]
pub struct Links {
    links: Mutex<HashMap<LinkId, Link>>,
    next: AtomicU64,
}

impl Links {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn table(&self) -> std::sync::MutexGuard<'_, HashMap<LinkId, Link>> {
        // The table holds no invariant a panicking holder could break.
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many links are open.
    pub fn len(&self) -> usize {
        self.table().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Starts carrying messages between `conn` and `sink`. Must run inside a
    /// Tokio runtime.
    pub fn attach(self: &Arc<Self>, conn: Connection, sink: impl EventSink) -> LinkId {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let sink: Arc<dyn EventSink> = Arc::new(sink);
        let finished = Arc::new(AtomicBool::new(false));
        let (_peer, mut reader, mut writer) = conn.split();
        let (tx, mut rx) = mpsc::channel::<Outgoing>(OUTGOING_BATCHES);

        // Holding the table while spawning keeps a reader that ends at once
        // from removing the link before it is inserted.
        let mut table = self.table();

        let reader_task = {
            let links = Arc::clone(self);
            let sink = Arc::clone(&sink);
            let finished = Arc::clone(&finished);
            tokio::spawn(async move {
                let reason = loop {
                    match reader.next().await {
                        Some(Ok(message)) => {
                            let text = message.to_value().to_string();
                            if !sink.deliver(LinkEvent::Message { text }) {
                                break None;
                            }
                        }
                        Some(Err(e)) if e.is_fatal() => break Some(e.to_string()),
                        Some(Err(e)) => {
                            tracing::debug!(error = %e, "skipping an unreadable message from the server");
                        }
                        None => break Some("the server closed the connection".to_owned()),
                    }
                };
                links.finish(id, &finished, sink.as_ref(), reason);
            })
        };

        let writer_task = {
            let links = Arc::clone(self);
            let sink = Arc::clone(&sink);
            let finished = Arc::clone(&finished);
            let reader = reader_task.abort_handle();
            async move {
                while let Some(item) = rx.recv().await {
                    match item {
                        Outgoing::Batch(messages) => {
                            for m in messages {
                                if let Err(e) = writer.feed(m).await {
                                    reader.abort();
                                    let reason = format!("cannot send to the server: {e}");
                                    links.finish(id, &finished, sink.as_ref(), Some(reason));
                                    return;
                                }
                            }
                            if let Err(e) = writer.flush().await {
                                reader.abort();
                                let reason = format!("cannot send to the server: {e}");
                                links.finish(id, &finished, sink.as_ref(), Some(reason));
                                return;
                            }
                        }
                        Outgoing::Close => break,
                    }
                }
                // Closed by the web view, or every sender dropped: close the
                // sending side cleanly (the peer reads end of file).
                let _ = writer.close().await;
            }
        };
        tokio::spawn(writer_task);

        table.insert(
            id,
            Link {
                outgoing: tx,
                finished,
                reader: reader_task.abort_handle(),
            },
        );
        id
    }

    /// Delivers the closing event once and forgets the link. `reason` is
    /// `None` when the web view stopped listening.
    fn finish(
        &self,
        id: LinkId,
        finished: &AtomicBool,
        sink: &dyn EventSink,
        reason: Option<String>,
    ) {
        if let Some(link) = self.table().remove(&id) {
            link.reader.abort();
        }
        if finished.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(reason) = reason {
            sink.deliver(LinkEvent::Closed {
                by: ClosedBy::Remote,
                reason,
            });
        }
    }

    /// Checks and queues messages for the server, in order.
    pub async fn send(&self, id: LinkId, texts: Vec<String>) -> Result<(), BridgeError> {
        let mut messages = Vec::with_capacity(texts.len());
        for text in texts {
            messages.push(parse(&text)?);
        }
        let outgoing = {
            let table = self.table();
            let link = table.get(&id).ok_or(BridgeError::NoSuchLink)?;
            link.outgoing.clone()
        };
        outgoing
            .send(Outgoing::Batch(messages))
            .await
            .map_err(|_| BridgeError::Closed)
    }

    /// Closes a link from the web view's side: what was queued is written,
    /// the sending side is closed, and no further events are delivered.
    /// Returns false when the link was already gone.
    pub async fn close(&self, id: LinkId) -> bool {
        let Some(link) = self.table().remove(&id) else {
            return false;
        };
        link.finished.store(true, Ordering::SeqCst);
        link.reader.abort();
        let _ = link.outgoing.send(Outgoing::Close).await;
        true
    }

    /// Closes every link at once (the page is reloading or the app quits).
    pub fn close_all(&self) {
        let links: Vec<Link> = self.table().drain().map(|(_, l)| l).collect();
        for link in links {
            link.finished.store(true, Ordering::SeqCst);
            link.reader.abort();
            let _ = link.outgoing.try_send(Outgoing::Close);
        }
    }
}

/// One message from the web view: JSON-RPC, within the size limit.
pub fn parse(text: &str) -> Result<Message, BridgeError> {
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(BridgeError::TooLarge {
            len: text.len(),
            max: MAX_MESSAGE_BYTES,
        });
    }
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| BridgeError::Malformed(e.to_string()))?;
    Message::from_value(value).map_err(|e| BridgeError::Malformed(e.to_string()))
}

#[cfg(test)]
mod tests;
