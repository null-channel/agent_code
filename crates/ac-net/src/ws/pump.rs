//! One task per WebSocket connection: moves messages between the socket and
//! the [`Connection`]'s channels, sends keepalive pings, and runs the close
//! handshake.

use std::future::Future as _;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use ac_protocol::framing::{FrameError, MAX_MESSAGE_BYTES};
use ac_protocol::jsonrpc::Message;
use futures::{Sink, SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message as WsMessage};
use tokio_util::sync::PollSender;

use super::Keepalive;
use crate::connection::Connection;
use crate::error::{RecvError, SendError};
use crate::line::id_of;
use crate::peer::PeerInfo;

/// Messages buffered in each direction between the pump and its user.
const CHANNEL: usize = 32;

/// How long to wait for the peer's Close frame after sending ours.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// The WebSocket limits: one message, one frame, both at the protocol limit.
pub(crate) fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
}

/// Starts the pump for `ws` and returns the connection that talks to it.
pub(crate) fn spawn_connection<S>(
    ws: WebSocketStream<S>,
    peer: PeerInfo,
    keepalive: Option<Keepalive>,
) -> Connection
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (in_tx, mut in_rx) = mpsc::channel(CHANNEL);
    let (out_tx, out_rx) = mpsc::channel(CHANNEL);
    let (done_tx, done_rx) = oneshot::channel();
    tokio::spawn(pump(ws, keepalive, in_tx, out_rx, done_tx));
    let incoming = futures::stream::poll_fn(move |cx| in_rx.poll_recv(cx));
    let outgoing = WsSink {
        tx: PollSender::new(out_tx),
        done: Some(done_rx),
    };
    Connection::new(peer, Box::pin(incoming), Box::pin(outgoing))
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

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

type Incoming = mpsc::Sender<Result<Message, RecvError>>;

/// Hands an item to the reader. While closing, never wait: the user may be
/// waiting for the close to finish before reading.
async fn deliver(tx: &Incoming, item: Result<Message, RecvError>, closing: bool) {
    if closing {
        let _ = tx.try_send(item);
    } else {
        let _ = tx.send(item).await;
    }
}

async fn pump<S>(
    ws: WebSocketStream<S>,
    keepalive: Option<Keepalive>,
    in_tx: Incoming,
    mut out_rx: mpsc::Receiver<String>,
    _done: oneshot::Sender<()>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = ws.split();
    let mut ticker = keepalive.map(|k| {
        let mut t = tokio::time::interval_at(Instant::now() + k.interval, k.interval);
        t.set_missed_tick_behavior(MissedTickBehavior::Delay);
        t
    });
    let mut last_seen = Instant::now();
    // Set once either side has sent a Close frame.
    let mut closing: Option<Instant> = None;

    loop {
        tokio::select! {
            out = out_rx.recv(), if closing.is_none() => match out {
                Some(text) => {
                    if let Err(e) = sink.send(WsMessage::text(text)).await {
                        deliver(&in_tx, Err(map_ws_error(e)), false).await;
                        break;
                    }
                }
                None => {
                    // The writer closed: start the close handshake.
                    closing = Some(Instant::now() + CLOSE_GRACE);
                    if sink.send(WsMessage::Close(None)).await.is_err() {
                        break;
                    }
                }
            },
            frame = stream.next() => {
                last_seen = Instant::now();
                match frame {
                    None => break,
                    Some(Ok(WsMessage::Text(text))) => {
                        deliver(&in_tx, decode_text(text.as_str()), closing.is_some()).await;
                        // Time spent waiting on the reader is not the peer's.
                        last_seen = Instant::now();
                    }
                    Some(Ok(WsMessage::Binary(_))) => {
                        deliver(&in_tx, Err(RecvError::BinaryFrame), closing.is_some()).await;
                    }
                    Some(Ok(WsMessage::Close(_))) => {
                        // tungstenite queues the reply; keep reading until
                        // the stream ends so it gets flushed.
                        closing.get_or_insert(Instant::now() + CLOSE_GRACE);
                    }
                    Some(Ok(_)) => {}
                    Some(Err(
                        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed,
                    )) => break,
                    Some(Err(e)) => {
                        if closing.is_none() {
                            deliver(&in_tx, Err(map_ws_error(e)), false).await;
                        }
                        break;
                    }
                }
            },
            () = tick(&mut ticker), if closing.is_none() => {
                let timeout = keepalive.map_or(Duration::MAX, |k| k.timeout);
                if last_seen.elapsed() >= timeout {
                    deliver(&in_tx, Err(RecvError::KeepaliveTimeout(timeout)), false).await;
                    break;
                }
                if sink.send(WsMessage::Ping(Default::default())).await.is_err() {
                    break;
                }
            },
            () = sleep_until(closing) => break,
        }
    }
    // Flush a pending Close reply, then drop the socket.
    let _ = tokio::time::timeout(Duration::from_secs(1), sink.close()).await;
}

/// The outgoing half: encodes and checks the size here, so an oversize
/// message is refused without reaching the pump.
struct WsSink {
    tx: PollSender<String>,
    /// Resolves when the pump has finished.
    done: Option<oneshot::Receiver<()>>,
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
        self.tx.send_item(text).map_err(|_| SendError::Closed)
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
