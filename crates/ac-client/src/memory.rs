//! An in-memory duplex transport, for tests and for running a client and a
//! server in one process.
//!
//! [`pair`] returns two connected ends. A message sent on one end arrives on
//! the other; dropping an end (or calling [`MemoryTransport::close`]) ends
//! the other end's stream, which the client sees as a lost connection.

use std::pin::Pin;
use std::task::{Context, Poll};

use ac_protocol::Message;
use futures::channel::mpsc;
use futures::{Sink, Stream, StreamExt};

/// The peer end of a memory transport is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("memory transport closed")]
pub struct MemoryClosed;

/// One end of an in-memory duplex connection.
#[derive(Debug)]
pub struct MemoryTransport {
    tx: mpsc::UnboundedSender<Message>,
    rx: mpsc::UnboundedReceiver<Message>,
}

/// Two connected ends.
pub fn pair() -> (MemoryTransport, MemoryTransport) {
    let (a_tx, b_rx) = mpsc::unbounded();
    let (b_tx, a_rx) = mpsc::unbounded();
    (
        MemoryTransport { tx: a_tx, rx: a_rx },
        MemoryTransport { tx: b_tx, rx: b_rx },
    )
}

impl MemoryTransport {
    /// Sends without waiting. Fails when the peer is gone.
    pub fn send_now(&self, msg: Message) -> Result<(), MemoryClosed> {
        self.tx.unbounded_send(msg).map_err(|_| MemoryClosed)
    }

    /// Closes the sending direction, ending the peer's stream.
    pub fn close(&mut self) {
        self.tx.close_channel();
    }

    /// Receives the next message; `None` when the peer is gone.
    pub async fn recv(&mut self) -> Option<Message> {
        self.rx.next().await
    }
}

impl Stream for MemoryTransport {
    type Item = Result<Message, MemoryClosed>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_next_unpin(cx).map(|m| m.map(Ok))
    }
}

impl Sink<Message> for MemoryTransport {
    type Error = MemoryClosed;

    fn poll_ready(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), MemoryClosed>> {
        Pin::new(&mut self.tx)
            .poll_ready(cx)
            .map_err(|_| MemoryClosed)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), MemoryClosed> {
        Pin::new(&mut self.tx)
            .start_send(item)
            .map_err(|_| MemoryClosed)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), MemoryClosed>> {
        Pin::new(&mut self.tx)
            .poll_flush(cx)
            .map_err(|_| MemoryClosed)
    }

    fn poll_close(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), MemoryClosed>> {
        Pin::new(&mut self.tx)
            .poll_close(cx)
            .map_err(|_| MemoryClosed)
    }
}
