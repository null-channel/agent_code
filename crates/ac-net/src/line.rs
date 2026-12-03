//! Line framing over any byte stream: stdio, Unix sockets, child processes
//! and in-memory pairs (protocol.md section 2).

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use ac_protocol::framing::{FrameError, MAX_MESSAGE_BYTES, decode_line, encode_line};
use ac_protocol::jsonrpc::{Message, RpcId};
use bytes::{Buf, BytesMut};
use futures::StreamExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::codec::{Decoder, Encoder, FramedRead, FramedWrite};

use crate::connection::{Connection, MessageSink, MessageStream};
use crate::error::{RecvError, SendError};
use crate::peer::PeerInfo;

/// One message per `\n`-terminated line, at most [`MAX_MESSAGE_BYTES`] bytes
/// before the terminator (a `\r` before it is tolerated).
///
/// An oversize line is discarded up to its newline and reported once as a
/// non-fatal [`RecvError::Malformed`]; reading goes on with the next line.
/// Blank lines are skipped. A final line without a terminator at end of file
/// is still decoded.
#[derive(Debug, Default)]
pub(crate) struct LineCodec {
    /// How far the buffer has been searched for a newline.
    searched: usize,
    /// Discarding an oversize line until its newline.
    discarding: bool,
}

/// The longest line accepted, counting a trailing `\r`.
const MAX_LINE: usize = MAX_MESSAGE_BYTES + 1;

type Decoded = Result<Message, RecvError>;

impl LineCodec {
    fn oversize(len: usize) -> RecvError {
        RecvError::Malformed {
            error: FrameError::TooLarge {
                len,
                max: MAX_MESSAGE_BYTES,
            },
            id: None,
        }
    }
}

/// Decodes one line body; `None` for a blank line.
fn decode_body(line: &[u8]) -> Option<Decoded> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    Some(decode_line(line).map_err(|error| {
        let id = match &error {
            FrameError::Message(_) => id_of(line),
            _ => None,
        };
        RecvError::Malformed { error, id }
    }))
}

/// The `id` of a JSON object that is not a valid message, if readable.
pub(crate) fn id_of(body: &[u8]) -> Option<RpcId> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    serde_json::from_value(value.get("id")?.clone()).ok()
}

impl Decoder for LineCodec {
    type Item = Decoded;
    type Error = io::Error;

    fn decode(&mut self, buf: &mut BytesMut) -> Result<Option<Decoded>, io::Error> {
        loop {
            let newline = buf[self.searched..]
                .iter()
                .position(|b| *b == b'\n')
                .map(|i| i + self.searched);
            match newline {
                Some(end) => {
                    self.searched = 0;
                    if self.discarding {
                        self.discarding = false;
                        buf.advance(end + 1);
                        continue;
                    }
                    let line = buf.split_to(end + 1);
                    if end > MAX_LINE {
                        return Ok(Some(Err(Self::oversize(end))));
                    }
                    match decode_body(&line) {
                        Some(item) => return Ok(Some(item)),
                        None => continue,
                    }
                }
                None if self.discarding => {
                    buf.clear();
                    self.searched = 0;
                    return Ok(None);
                }
                None if buf.len() > MAX_LINE => {
                    // Too long already: drop what we have and skip to the
                    // next newline.
                    let len = buf.len();
                    buf.clear();
                    self.searched = 0;
                    self.discarding = true;
                    return Ok(Some(Err(Self::oversize(len))));
                }
                None => {
                    self.searched = buf.len();
                    return Ok(None);
                }
            }
        }
    }

    fn decode_eof(&mut self, buf: &mut BytesMut) -> Result<Option<Decoded>, io::Error> {
        if let Some(item) = self.decode(buf)? {
            return Ok(Some(item));
        }
        self.searched = 0;
        if self.discarding || buf.is_empty() {
            self.discarding = false;
            buf.clear();
            return Ok(None);
        }
        let line = buf.split();
        Ok(decode_body(&line))
    }
}

impl Encoder<Message> for LineCodec {
    type Error = SendError;

    fn encode(&mut self, item: Message, dst: &mut BytesMut) -> Result<(), SendError> {
        let line = encode_line(&item)?;
        dst.extend_from_slice(&line);
        Ok(())
    }
}

/// Builds a line-framed connection over a reader and a writer.
///
/// This covers the process's own stdin and stdout (see [`stdio`]), the halves
/// of a socket, or any pipe. Closing the connection's sink flushes and shuts
/// down `writer`.
pub fn from_io<R, W>(reader: R, writer: W, peer: PeerInfo) -> Connection
where
    R: AsyncRead + Send + 'static,
    W: AsyncWrite + Send + 'static,
{
    Connection::new(peer, line_stream(reader), line_sink(writer))
}

/// A line-framed connection over this process's stdin and stdout.
///
/// Tokio reads stdin on a blocking thread, so a runtime may wait for one
/// more line from stdin before it can shut down.
pub fn stdio() -> Connection {
    from_io(tokio::io::stdin(), tokio::io::stdout(), PeerInfo::stdio())
}

/// Two connected in-memory connections, for tests and in-process clients.
/// Both peers are [`crate::TransportKind::Memory`] and trusted.
pub fn memory_pair() -> (Connection, Connection) {
    const BUFFER: usize = 256 * 1024;
    let (a, b) = tokio::io::duplex(BUFFER);
    let (ar, aw) = tokio::io::split(a);
    let (br, bw) = tokio::io::split(b);
    (
        from_io(ar, aw, PeerInfo::memory()),
        from_io(br, bw, PeerInfo::memory()),
    )
}

pub(crate) fn line_stream<R>(reader: R) -> MessageStream
where
    R: AsyncRead + Send + 'static,
{
    let framed = FramedRead::new(reader, LineCodec::default());
    Box::pin(framed.map(|item| match item {
        Ok(decoded) => decoded,
        Err(e) => Err(RecvError::Io(e)),
    }))
}

pub(crate) fn line_sink<W>(writer: W) -> MessageSink
where
    W: AsyncWrite + Send + 'static,
{
    Box::pin(FramedWrite::new(writer, LineCodec::default()))
}

/// A writer that drops the inner writer on shutdown, so that a pipe (such as
/// a child's stdin) is really closed and the reader sees end of file.
pub(crate) struct DropOnShutdown<W> {
    inner: Option<W>,
}

impl<W> DropOnShutdown<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self { inner: Some(inner) }
    }
}

fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "writer already shut down")
}

impl<W: AsyncWrite + Unpin> AsyncWrite for DropOnShutdown<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.inner.as_mut() {
            Some(w) => Pin::new(w).poll_write(cx, buf),
            None => Poll::Ready(Err(closed())),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.inner.as_mut() {
            Some(w) => Pin::new(w).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let Some(w) = self.inner.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let result = std::task::ready!(Pin::new(w).poll_shutdown(cx));
        self.inner = None;
        Poll::Ready(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(input: &[u8]) -> Vec<Decoded> {
        let mut codec = LineCodec::default();
        let mut buf = BytesMut::from(input);
        let mut out = Vec::new();
        while let Some(item) = codec.decode(&mut buf).unwrap() {
            out.push(item);
        }
        while let Some(item) = codec.decode_eof(&mut buf).unwrap() {
            out.push(item);
        }
        out
    }

    #[test]
    fn decodes_lines_skips_blanks_and_reads_last_unterminated_line() {
        let input = b"{\"jsonrpc\":\"2.0\",\"method\":\"a\"}\r\n\n  \n{\"jsonrpc\":\"2.0\",\"method\":\"b\"}";
        let out = decode_all(input);
        let methods: Vec<_> = out
            .iter()
            .map(|m| m.as_ref().unwrap().method().unwrap().to_owned())
            .collect();
        assert_eq!(methods, ["a", "b"]);
    }

    #[test]
    fn malformed_lines_are_reported_with_their_id() {
        let input = b"not json\n{\"jsonrpc\":\"1.0\",\"id\":7,\"method\":\"x\"}\n";
        let out = decode_all(input);
        assert_eq!(out.len(), 2);
        match &out[0] {
            Err(RecvError::Malformed {
                error: FrameError::Json(_),
                id: None,
            }) => {}
            other => panic!("unexpected {other:?}"),
        }
        match &out[1] {
            Err(RecvError::Malformed {
                error: FrameError::Message(_),
                id: Some(RpcId::Number(7)),
            }) => {}
            other => panic!("unexpected {other:?}"),
        }
        let resp = out[1].as_ref().unwrap_err().to_error_response().unwrap();
        assert_eq!(resp.id, Some(RpcId::Number(7)));
    }

    #[test]
    fn oversize_line_is_skipped_once_in_pieces() {
        let mut codec = LineCodec::default();
        let mut buf = BytesMut::new();
        let chunk = vec![b'x'; 1024 * 1024];
        let mut errors = 0;
        // Feed 20 MiB without a newline, in 1 MiB pieces.
        for _ in 0..20 {
            buf.extend_from_slice(&chunk);
            while let Some(item) = codec.decode(&mut buf).unwrap() {
                assert!(matches!(item, Err(RecvError::Malformed { .. })));
                errors += 1;
            }
        }
        buf.extend_from_slice(b"tail\n{\"jsonrpc\":\"2.0\",\"method\":\"ok\"}\n");
        let next = codec.decode(&mut buf).unwrap().unwrap().unwrap();
        assert_eq!(errors, 1);
        assert_eq!(next.method(), Some("ok"));
    }
}
