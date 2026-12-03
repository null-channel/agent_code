//! The one connection type every transport returns.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use ac_protocol::jsonrpc::Message;
use futures::{Sink, SinkExt, Stream, StreamExt};
use tokio::sync::watch;

use crate::error::{RecvError, SendError};
use crate::peer::PeerInfo;

/// A boxed stream of incoming messages.
pub type MessageStream = Pin<Box<dyn Stream<Item = Result<Message, RecvError>> + Send>>;

/// A boxed sink of outgoing messages.
pub type MessageSink = Pin<Box<dyn Sink<Message, Error = SendError> + Send>>;

/// A JSON-RPC connection over any transport.
///
/// It is a [`Stream`] of incoming messages and a [`Sink`] of outgoing ones.
/// Both directions enforce [`ac_protocol::framing::MAX_MESSAGE_BYTES`]: a
/// message over the limit is refused by the sink ([`SendError::TooLarge`])
/// and reported by the stream ([`RecvError`]).
///
/// The stream yields `Err` for an unreadable message and goes on (see
/// [`RecvError::is_fatal`]); it ends (`None`) when the peer closes its
/// sending side or the transport fails.
///
/// Closing the sink ([`SinkExt::close`] or [`Connection::close`]) flushes,
/// then closes the sending side: a line transport shuts down its write half
/// (the peer reads end of file, and this side can still read), a WebSocket
/// sends a Close frame. Dropping the connection closes it abruptly.
///
/// # When a send completes
///
/// A completed send means the message was accepted for sending, not that it
/// reached the peer or even the socket. On a WebSocket it is queued for the
/// connection's task, which writes it later; on line transports it has been
/// handed to the operating system. A caller that must know everything was
/// written before it goes on (for example before the process exits) calls
/// [`Connection::wait_written`], or closes the connection: [`Connection::close`]
/// returns after everything queued has been written or the connection has
/// failed.
pub struct Connection {
    peer: PeerInfo,
    reader: ConnectionReader,
    writer: ConnectionWriter,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Builds a connection from a boxed stream and sink. Transports in this
    /// crate use it; other crates may too (for an adapter or a test double).
    pub fn new(peer: PeerInfo, incoming: MessageStream, outgoing: MessageSink) -> Self {
        Self {
            peer,
            reader: ConnectionReader { inner: incoming },
            writer: ConnectionWriter {
                inner: outgoing,
                written: None,
            },
        }
    }

    /// Attaches the counter of messages written by a transport whose sink
    /// only queues (WebSocket).
    pub(crate) fn with_written_tracker(mut self, tracker: WrittenTracker) -> Self {
        self.writer.written = Some(tracker);
        self
    }

    /// Facts about the peer.
    pub fn peer(&self) -> &PeerInfo {
        &self.peer
    }

    /// Splits into independently owned halves, for a reader task and a
    /// writer task.
    pub fn split(self) -> (PeerInfo, ConnectionReader, ConnectionWriter) {
        (self.peer, self.reader, self.writer)
    }

    /// Receives the next message; `None` when the stream has ended.
    pub async fn recv(&mut self) -> Option<Result<Message, RecvError>> {
        self.reader.next().await
    }

    /// Sends one message and flushes it. Completing means the message was
    /// queued or handed to the operating system, not that it was delivered
    /// (see [When a send completes](Connection#when-a-send-completes)).
    pub async fn send(&mut self, message: Message) -> Result<(), SendError> {
        self.writer.send(message).await
    }

    /// Waits until every message sent so far has been written to the
    /// underlying socket or pipe. See [`ConnectionWriter::wait_written`].
    pub async fn wait_written(&mut self) -> Result<(), SendError> {
        self.writer.wait_written().await
    }

    /// Flushes and closes the sending side. The receiving side stays open
    /// until the peer closes too.
    pub async fn close(&mut self) -> Result<(), SendError> {
        self.writer.close().await
    }
}

impl Stream for Connection {
    type Item = Result<Message, RecvError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.reader).poll_next(cx)
    }
}

impl Sink<Message> for Connection {
    type Error = SendError;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        Pin::new(&mut self.writer).poll_ready(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), SendError> {
        Pin::new(&mut self.writer).start_send(item)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        Pin::new(&mut self.writer).poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        Pin::new(&mut self.writer).poll_close(cx)
    }
}

/// The receiving half of a [`Connection`].
pub struct ConnectionReader {
    inner: MessageStream,
}

impl fmt::Debug for ConnectionReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionReader").finish_non_exhaustive()
    }
}

impl Stream for ConnectionReader {
    type Item = Result<Message, RecvError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

/// The sending half of a [`Connection`].
///
/// A completed send means the message was queued, not that it reached the
/// socket; see [`ConnectionWriter::wait_written`].
pub struct ConnectionWriter {
    inner: MessageSink,
    written: Option<WrittenTracker>,
}

impl ConnectionWriter {
    /// Waits until every message sent so far has been written to the
    /// underlying socket or pipe (on a WebSocket: framed, written and
    /// flushed by the connection's task). It does not wait for the peer to
    /// read them.
    ///
    /// Fails with [`SendError::Closed`] when the connection ended before
    /// everything was written; such messages were lost. Messages sent while
    /// this waits are not waited for.
    pub async fn wait_written(&mut self) -> Result<(), SendError> {
        self.flush().await?;
        if let Some(tracker) = self.written.as_mut() {
            tracker.wait().await?;
        }
        Ok(())
    }
}

/// Counts messages a queueing sink accepted against those its task wrote.
pub(crate) struct WrittenTracker {
    queued: Arc<AtomicU64>,
    written: watch::Receiver<u64>,
}

impl WrittenTracker {
    /// `queued` is raised by the sink for each accepted message; `written`
    /// by the task for each message written. The task drops its sender when
    /// it ends.
    pub(crate) fn new(queued: Arc<AtomicU64>, written: watch::Receiver<u64>) -> Self {
        Self { queued, written }
    }

    async fn wait(&mut self) -> Result<(), SendError> {
        let target = self.queued.load(Ordering::SeqCst);
        self.written
            .wait_for(|n| *n >= target)
            .await
            .map(|_| ())
            .map_err(|_| SendError::Closed)
    }
}

impl fmt::Debug for ConnectionWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionWriter").finish_non_exhaustive()
    }
}

impl Sink<Message> for ConnectionWriter {
    type Error = SendError;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        self.inner.as_mut().poll_ready(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), SendError> {
        self.inner.as_mut().start_send(item)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        self.inner.as_mut().poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        self.inner.as_mut().poll_close(cx)
    }
}
