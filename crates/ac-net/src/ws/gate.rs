//! What a server-side WebSocket may do before its peer has authenticated.
//!
//! Until the server answers the peer's `initialize` with a result, the
//! connection is *unauthenticated*: the only calls it may make are
//! `auth/pair/redeem` and `initialize`, so it may send only
//! [`super::WsServerConfig::unauthenticated_bytes`] in total (all frames,
//! control frames included; so no message larger than that), it must
//! authenticate by the handshake deadline, and it holds a place in the
//! pending pool ([`super::admission`]). Anything more closes it.
//!
//! This is the one place the transport looks at a method name: it notes the
//! ids of incoming `initialize` requests and, when a successful response to
//! one of them is sent, lifts the limits and moves the connection to the
//! authenticated pool before the response reaches the socket. The server
//! still decides who is authenticated; the transport only watches its
//! answer.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use ac_protocol::jsonrpc::{Message, RpcId};
use ac_protocol::methods::names::INITIALIZE;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::admission::Pending;
use super::frames::FrameScan;

/// `initialize` ids remembered at once; a peer has no reason to send more
/// than one.
const MAX_INITIALIZE_IDS: usize = 4;

/// The most read from the socket in one go while unauthenticated.
const SCRATCH: usize = 8 * 1024;

#[derive(Default)]
struct Inner {
    /// The place in the pending pool, until promoted.
    pending: Option<Pending>,
    /// The place in the authenticated pool, once promoted.
    permit: Option<OwnedSemaphorePermit>,
    initialize_ids: Vec<RpcId>,
}

/// One server-side connection's authentication state.
pub(crate) struct Gate {
    open: AtomicBool,
    /// Bytes the peer may still send while unauthenticated.
    remaining: AtomicUsize,
    limit: usize,
    deadline: Instant,
    /// Cancelled when the connection is closed to make room, or when it
    /// authenticated but the authenticated pool is full.
    closed: CancellationToken,
    inner: Mutex<Inner>,
}

impl Gate {
    /// An unauthenticated connection holding `pending`, allowed `limit`
    /// bytes until it authenticates, at most `timeout` after it was
    /// accepted.
    pub(crate) fn new(pending: Pending, limit: usize, timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            open: AtomicBool::new(false),
            remaining: AtomicUsize::new(limit),
            limit,
            deadline: pending.accepted() + timeout,
            closed: pending.evicted(),
            inner: Mutex::new(Inner {
                pending: Some(pending),
                ..Inner::default()
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the peer has authenticated.
    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }

    /// The byte allowance before authentication.
    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// Whether the peer used up its allowance without authenticating.
    pub(crate) fn exhausted(&self) -> bool {
        !self.is_open() && self.remaining.load(Ordering::SeqCst) == 0
    }

    /// When an unauthenticated connection is closed.
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Cancelled when the connection must close (see the field).
    pub(crate) fn closed(&self) -> &CancellationToken {
        &self.closed
    }

    /// Notes an incoming message: remembers the id of an `initialize`.
    pub(crate) fn received(&self, msg: &Message) {
        if self.is_open() {
            return;
        }
        if let Message::Request(r) = msg
            && r.method == INITIALIZE
        {
            let mut inner = self.lock();
            if inner.initialize_ids.len() < MAX_INITIALIZE_IDS {
                inner.initialize_ids.push(r.id.clone());
            }
        }
    }

    /// Looks at an outgoing message before it is queued. A successful
    /// answer to an `initialize` opens the gate. Returns `false` when the
    /// connection must close instead of sending it: it authenticated but
    /// was closed to make room, or the authenticated pool is full.
    pub(crate) fn sending(&self, msg: &Message) -> bool {
        if self.is_open() {
            return true;
        }
        let Message::Response(r) = msg else {
            return true;
        };
        let mut inner = self.lock();
        let answers_initialize = r.outcome.is_ok()
            && r.id
                .as_ref()
                .is_some_and(|id| inner.initialize_ids.contains(id));
        if !answers_initialize {
            return true;
        }
        let promoted = match inner.pending.take() {
            Some(p) => p.promote(),
            None => Err(super::admission::Refused::Evicted),
        };
        match promoted {
            Ok(permit) => {
                inner.permit = Some(permit);
                inner.initialize_ids = Vec::new();
                self.open.store(true, Ordering::SeqCst);
                true
            }
            Err(why) => {
                tracing::warn!(?why, "closing an authenticated WebSocket: no room");
                self.closed.cancel();
                false
            }
        }
    }

    /// Frees the connection's place in either pool (the connection ended).
    pub(crate) fn release(&self) {
        let mut inner = self.lock();
        inner.pending = None;
        inner.permit = None;
    }

    fn take(&self, n: usize) {
        self.remaining.fetch_sub(n, Ordering::SeqCst);
    }

    /// Uses up the allowance: the peer announced more than it may send.
    fn exhaust(&self) {
        self.remaining.store(0, Ordering::SeqCst);
    }

    fn remaining(&self) -> usize {
        self.remaining.load(Ordering::SeqCst)
    }
}

/// The upgraded socket, reading at most the gate's allowance until the
/// gate opens. Past it, reads fail, which ends the connection.
pub(crate) struct Metered<S> {
    inner: S,
    gate: Arc<Gate>,
    scratch: Vec<u8>,
    frames: FrameScan,
}

impl<S> Metered<S> {
    pub(crate) fn new(inner: S, gate: Arc<Gate>) -> Self {
        Self {
            inner,
            gate,
            scratch: Vec::new(),
            frames: FrameScan::default(),
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Metered<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.gate.is_open() {
            this.scratch = Vec::new();
            return Pin::new(&mut this.inner).poll_read(cx, buf);
        }
        let remaining = this.gate.remaining();
        if remaining == 0 {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the peer sent too much before authenticating",
            )));
        }
        let want = remaining.min(buf.remaining()).min(SCRATCH);
        if want == 0 {
            return Poll::Ready(Ok(()));
        }
        this.scratch.resize(want, 0);
        let mut tmp = ReadBuf::new(&mut this.scratch[..want]);
        ready!(Pin::new(&mut this.inner).poll_read(cx, &mut tmp))?;
        let got = tmp.filled();
        if !this.frames.feed(got, remaining) {
            // A frame larger than the allowance: refuse it at its header,
            // before anything reserves room for it.
            this.gate.exhaust();
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the peer announced a frame larger than it may send before authenticating",
            )));
        }
        buf.put_slice(got);
        this.gate.take(got.len());
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Metered<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}
