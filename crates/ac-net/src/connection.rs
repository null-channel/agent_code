//! The one connection type every transport returns.

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use ac_protocol::jsonrpc::Message;
use futures::{Sink, SinkExt, Stream, StreamExt};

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
            writer: ConnectionWriter { inner: outgoing },
        }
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

    /// Sends one message and flushes it.
    pub async fn send(&mut self, message: Message) -> Result<(), SendError> {
        self.writer.send(message).await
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
pub struct ConnectionWriter {
    inner: MessageSink,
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
