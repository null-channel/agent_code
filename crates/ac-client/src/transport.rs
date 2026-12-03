//! Transports and connectors.
//!
//! A transport is anything that is a [`Stream`] of protocol [`Message`]s and
//! a [`Sink`] for them. The client does not care how bytes travel: `ac-net`
//! hands in Unix socket, WebSocket and stdio connections; tests use
//! [`crate::memory`].
//!
//! A transport that meets a malformed frame should skip it (and log it)
//! rather than yield an error: an `Err` item, like the end of the stream,
//! counts as the connection being lost, and the client reconnects.
//!
//! A [`Connector`] produces a fresh transport for every connection attempt.
//! Any `Fn() -> impl Future<Output = Result<T, E>>` is one, where `T` is a
//! transport.

use std::future::Future;
use std::pin::Pin;

use ac_protocol::Message;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use futures::{FutureExt, Sink, SinkExt, Stream, StreamExt, TryStreamExt};

use crate::error::BoxError;

/// A type-erased transport: the read half and the write half of one
/// connection.
pub struct BoxTransport {
    pub(crate) stream: BoxStream<'static, Result<Message, BoxError>>,
    pub(crate) sink: Pin<Box<dyn Sink<Message, Error = BoxError> + Send>>,
}

impl std::fmt::Debug for BoxTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BoxTransport")
    }
}

impl BoxTransport {
    /// Erases a transport that is both a stream and a sink of messages.
    pub fn new<T, E>(transport: T) -> Self
    where
        T: Stream<Item = Result<Message, E>> + Sink<Message, Error = E> + Send + 'static,
        E: Into<BoxError> + 'static,
    {
        let (sink, stream) = transport.split();
        Self::from_parts(stream, sink)
    }

    /// Builds a transport from separate read and write halves.
    pub fn from_parts<St, Si, E1, E2>(stream: St, sink: Si) -> Self
    where
        St: Stream<Item = Result<Message, E1>> + Send + 'static,
        Si: Sink<Message, Error = E2> + Send + 'static,
        E1: Into<BoxError> + 'static,
        E2: Into<BoxError> + 'static,
    {
        Self {
            stream: stream.map_err(Into::into).boxed(),
            sink: Box::pin(sink.sink_map_err(Into::into)),
        }
    }
}

/// Produces a fresh transport for each connection attempt. Called once for
/// the first connection and again for every reconnect.
pub trait Connector: Send + Sync + 'static {
    /// Opens a new connection.
    fn connect(&self) -> BoxFuture<'static, Result<BoxTransport, BoxError>>;
}

impl<F, Fut, T, E1, E2> Connector for F
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<T, E1>> + Send + 'static,
    T: Stream<Item = Result<Message, E2>> + Sink<Message, Error = E2> + Send + 'static,
    E1: Into<BoxError> + 'static,
    E2: Into<BoxError> + 'static,
{
    fn connect(&self) -> BoxFuture<'static, Result<BoxTransport, BoxError>> {
        (self)()
            .map(|r| r.map(BoxTransport::new).map_err(Into::into))
            .boxed()
    }
}
