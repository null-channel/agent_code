//! One task per WebSocket connection: moves messages between the socket and
//! the [`Connection`]'s channels, sends keepalive pings, and runs the close
//! handshake.

use std::future::Future as _;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use ac_protocol::framing::{FrameError, MAX_MESSAGE_BYTES};
use ac_protocol::jsonrpc::Message;
use futures::{Sink, SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message as WsMessage};
use tokio_util::sync::PollSender;

use super::Keepalive;
use super::gate::Gate;
use crate::connection::{Connection, WrittenTracker};
use crate::error::{RecvError, SendError};
use crate::line::id_of;
use crate::peer::PeerInfo;

/// Messages buffered in each direction between the pump and its user.
const CHANNEL: usize = 32;

/// The shortest ping interval; a shorter one (including zero) is raised to it.
const MIN_PING_INTERVAL: Duration = Duration::from_millis(1);

/// How long to wait for the peer's Close frame after sending ours.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// The WebSocket limits: one message, one frame, both at the protocol limit.
pub(crate) fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
}

/// How the pump sends: keepalive, the send timeout, and the count of
/// messages written to the socket.
struct Settings {
    keepalive: Option<Keepalive>,
    send_timeout: Duration,
    written: watch::Sender<u64>,
    gate: Option<Arc<Gate>>,
}

/// Starts the pump for `ws` and returns the connection that talks to it.
///
/// `gate` (server side only) holds the connection's place in the
/// listener's pools until the pump ends, and the limits that apply until
/// the peer authenticates.
pub(crate) fn spawn_connection<S>(
    ws: WebSocketStream<S>,
    peer: PeerInfo,
    keepalive: Option<Keepalive>,
    send_timeout: Duration,
    gate: Option<Arc<Gate>>,
) -> Connection
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (in_tx, mut in_rx) = mpsc::channel(CHANNEL);
    let (out_tx, out_rx) = mpsc::channel(CHANNEL);
    let (done_tx, done_rx) = oneshot::channel();
    let (written_tx, written_rx) = watch::channel(0);
    let settings = Settings {
        keepalive,
        send_timeout,
        written: written_tx,
        gate: gate.clone(),
    };
    tokio::spawn(pump(ws, settings, in_tx, out_rx, done_tx));
    let incoming = futures::stream::poll_fn(move |cx| in_rx.poll_recv(cx));
    let queued = Arc::new(AtomicU64::new(0));
    let outgoing = WsSink {
        tx: PollSender::new(out_tx),
        done: Some(done_rx),
        queued: Arc::clone(&queued),
        gate,
    };
    Connection::new(peer, Box::pin(incoming), Box::pin(outgoing))
        .with_written_tracker(WrittenTracker::new(queued, written_rx))
}

/// Decodes one text frame. Unlike line framing, a text frame may contain
/// newlines (pretty-printed JSON).
pub(crate) fn decode_text(text: &str) -> Result<Message, RecvError> {
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(RecvError::Malformed {
            error: FrameError::TooLarge {
                len: text.len(),
                max: MAX_MESSAGE_BYTES,
            },
            id: None,
        });
    }
    if text.trim().is_empty() {
        return Err(RecvError::Malformed {
            error: FrameError::Empty,
            id: None,
        });
    }
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| RecvError::Malformed {
            error: FrameError::Json(e.to_string()),
            id: None,
        })?;
    Message::from_value(value).map_err(|e| RecvError::Malformed {
        error: FrameError::Message(e),
        id: id_of(text.as_bytes()),
    })
}

fn map_ws_error(e: tungstenite::Error) -> RecvError {
    match e {
        tungstenite::Error::Capacity(_) => RecvError::TooLarge {
            max: MAX_MESSAGE_BYTES,
        },
        tungstenite::Error::Io(e) => RecvError::Io(e),
        other => RecvError::WebSocket(other.to_string()),
    }
}

async fn tick(ticker: &mut Option<Interval>) {
    match ticker {
        Some(t) => {
            t.tick().await;
        }
        None => std::future::pending().await,
    }
}

/// Resolves when the gate says the connection must close.
async fn closed(gate: Option<&Arc<Gate>>) {
    match gate {
        Some(g) => g.closed().cancelled().await,
        None => std::future::pending().await,
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// How long one frame may take to send, and how running out is reported.
#[derive(Debug, Clone, Copy)]
struct SendLimit {
    timeout: Duration,
    /// The limit is the keepalive timeout (shorter than the send timeout).
    keepalive: bool,
}

impl SendLimit {
    /// The send timeout, or the keepalive timeout when that is shorter: a
    /// peer silent for that long is gone anyway.
    fn new(send_timeout: Duration, keepalive: Option<Keepalive>) -> Self {
        match keepalive {
            Some(k) if k.timeout < send_timeout => Self {
                timeout: k.timeout,
                keepalive: true,
            },
            _ => Self {
                timeout: send_timeout,
                keepalive: false,
            },
        }
    }

    fn error(self) -> RecvError {
        if self.keepalive {
            RecvError::KeepaliveTimeout(self.timeout)
        } else {
            RecvError::SendTimeout(self.timeout)
        }
    }
}

/// Sends and flushes one frame. A peer that has not taken it within the
/// limit (it stopped reading and the socket buffers are full) is gone: the
/// pump cannot ping, read or close while it waits. The limit applies
/// whether or not keepalive is on.
async fn send_frame<K>(
    sink: &mut K,
    frame: WsMessage,
    limit: SendLimit,
) -> Result<(), Option<RecvError>>
where
    K: Sink<WsMessage, Error = tungstenite::Error> + Unpin,
{
    match tokio::time::timeout(limit.timeout, sink.send(frame)).await {
        Ok(result) => result.map_err(|e| Some(map_ws_error(e))),
        Err(_) => Err(Some(limit.error())),
    }
}

type Item = Result<Message, RecvError>;
type Incoming = mpsc::Sender<Item>;

/// Runs one connection, then hands a fatal error (if any) to the reader.
///
/// The final error is delivered only after the socket is closed and the
/// outgoing channel and close signal are dropped, so waiting for a slow
/// reader never blocks a writer or [`WsSink::poll_close`].
async fn pump<S>(
    ws: WebSocketStream<S>,
    settings: Settings,
    in_tx: Incoming,
    out_rx: mpsc::Receiver<String>,
    done: oneshot::Sender<()>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let gate = settings.gate.clone();
    let fatal = run(ws, settings, &in_tx, out_rx, done).await;
    if let Some(gate) = gate {
        gate.release();
    }
    if let Some(error) = fatal {
        // Fails at once if the reader is gone.
        let _ = in_tx.send(Err(error)).await;
    }
}

/// The connection loop. Returns the fatal error that ended it, if any.
///
/// Incoming frames are read only when the reader has room for one (a
/// reserved permit), so a slow reader applies backpressure to the peer
/// without stopping outgoing messages or pings: sending never waits for
/// the reader, as on a socket.
async fn run<S>(
    ws: WebSocketStream<S>,
    settings: Settings,
    in_tx: &Incoming,
    mut out_rx: mpsc::Receiver<String>,
    _done: oneshot::Sender<()>,
) -> Option<RecvError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let Settings {
        keepalive,
        send_timeout,
        written,
        gate,
    } = settings;
    let limit = SendLimit::new(send_timeout, keepalive);
    let (mut sink, mut stream) = ws.split();
    let mut ticker = keepalive.map(|k| {
        // A zero period would panic in `interval_at`.
        let period = k.interval.max(MIN_PING_INTERVAL);
        let mut t = tokio::time::interval_at(Instant::now() + period, period);
        t.set_missed_tick_behavior(MissedTickBehavior::Delay);
        t
    });
    let mut last_seen = Instant::now();
    // Set once either side has sent a Close frame.
    let mut closing: Option<Instant> = None;
    // Room for one item in the reader's queue.
    let mut permit: Option<mpsc::Permit<'_, Item>> = None;
    // The reader was dropped: frames are read and discarded.
    let mut reader_gone = false;

    let fatal = loop {
        // While closing, never wait for the reader: the user may be waiting
        // for the close to finish before reading.
        let readable = permit.is_some() || reader_gone || closing.is_some();
        // Unauthenticated: the handshake deadline and eviction apply.
        let unauthenticated = gate.as_ref().filter(|g| !g.is_open() && closing.is_none());
        tokio::select! {
            out = out_rx.recv(), if closing.is_none() => match out {
                Some(text) => {
                    if let Err(e) = send_frame(&mut sink, WsMessage::text(text), limit).await {
                        break e;
                    }
                    written.send_modify(|n| *n += 1);
                }
                None => {
                    // The writer closed: start the close handshake.
                    closing = Some(Instant::now() + CLOSE_GRACE);
                    if send_frame(&mut sink, WsMessage::Close(None), limit).await.is_err() {
                        break None;
                    }
                }
            },
            reserved = in_tx.reserve(), if !readable => match reserved {
                Ok(p) => permit = Some(p),
                Err(_) => reader_gone = true,
            },
            frame = stream.next(), if readable => {
                last_seen = Instant::now();
                let item = match frame {
                    None => break None,
                    Some(Ok(WsMessage::Text(text))) => {
                        let item = decode_text(text.as_str());
                        if let (Some(g), Ok(m)) = (&gate, &item) {
                            g.received(m);
                        }
                        item
                    }
                    Some(Ok(WsMessage::Binary(_))) => Err(RecvError::BinaryFrame),
                    Some(Ok(WsMessage::Close(_))) => {
                        // tungstenite queues the reply; keep reading until
                        // the stream ends so it gets flushed.
                        closing.get_or_insert(Instant::now() + CLOSE_GRACE);
                        continue;
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(
                        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed,
                    )) => break None,
                    Some(Err(_)) if gate.as_ref().is_some_and(|g| g.exhausted()) => {
                        break gate.as_ref().map(|g| RecvError::TooLarge { max: g.limit() });
                    }
                    Some(Err(e)) => break closing.is_none().then(|| map_ws_error(e)),
                };
                match permit.take() {
                    Some(p) => p.send(item),
                    None => {
                        let _ = in_tx.try_send(item);
                    }
                }
            },
            () = tick(&mut ticker), if closing.is_none() => {
                if permit.is_none() && !reader_gone && in_tx.capacity() == 0 {
                    // Not reading because the reader is behind: the silence
                    // is ours, not the peer's.
                    last_seen = Instant::now();
                }
                let timeout = keepalive.map_or(Duration::MAX, |k| k.timeout);
                if last_seen.elapsed() >= timeout {
                    break Some(RecvError::KeepaliveTimeout(timeout));
                }
                if let Err(e) = send_frame(&mut sink, WsMessage::Ping(Default::default()), limit).await {
                    break e;
                }
            },
            () = sleep_until(closing) => break None,
            () = sleep_until(unauthenticated.map(|g| g.deadline())), if unauthenticated.is_some() => {
                if gate.as_ref().is_some_and(|g| !g.is_open()) {
                    break Some(RecvError::Io(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "the peer did not authenticate in time",
                    )));
                }
            },
            () = closed(gate.as_ref()) => {
                break Some(RecvError::Io(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "closed to make room for other connections",
                )));
            },
        }
    };
    drop(permit);
    // Flush a pending Close reply, then drop the socket.
    let _ = tokio::time::timeout(limit.timeout.min(Duration::from_secs(1)), sink.close()).await;
    fatal
}

/// The outgoing half: encodes and checks the size here, so an oversize
/// message is refused without reaching the pump.
///
/// A send completes once the message is in the pump's queue, not when it
/// reaches the socket; flushing does not wait for the pump either. Use
/// [`Connection::wait_written`] to wait for the socket, or close, which
/// returns after the pump has written everything queued (or given up).
struct WsSink {
    tx: PollSender<String>,
    /// Resolves when the pump has finished.
    done: Option<oneshot::Receiver<()>>,
    /// Messages handed to the pump so far.
    queued: Arc<AtomicU64>,
    /// Server side: watches for the answer to `initialize`.
    gate: Option<Arc<Gate>>,
}

impl Sink<Message> for WsSink {
    type Error = SendError;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        self.tx.poll_reserve(cx).map_err(|_| SendError::Closed)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), SendError> {
        let text = serde_json::to_string(&item).map_err(|e| SendError::Encode(e.to_string()))?;
        if text.len() > MAX_MESSAGE_BYTES {
            return Err(SendError::TooLarge {
                len: text.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        if let Some(gate) = &self.gate
            && !gate.sending(&item)
        {
            self.tx.close();
            return Err(SendError::Closed);
        }
        self.tx.send_item(text).map_err(|_| SendError::Closed)?;
        self.queued.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), SendError>> {
        self.tx.close();
        if let Some(done) = self.done.as_mut() {
            // Either value means the pump is gone.
            let _ = ready!(Pin::new(done).poll(cx));
            self.done = None;
        }
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_frames_may_be_pretty_printed() {
        let m = decode_text("{\n  \"jsonrpc\": \"2.0\",\n  \"method\": \"x\"\n}").unwrap();
        assert_eq!(m.method(), Some("x"));
    }

    #[test]
    fn bad_text_frames_are_malformed() {
        for bad in ["", "  ", "nope", "[1]", "{\"jsonrpc\":\"2.0\"}"] {
            let err = decode_text(bad).unwrap_err();
            assert!(!err.is_fatal(), "{bad:?}");
        }
    }
}
