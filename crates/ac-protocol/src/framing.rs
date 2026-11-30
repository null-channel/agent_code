//! Line framing for stdio and Unix socket transports (protocol.md section 2).
//!
//! One JSON object per line, `\n` terminated, no embedded newlines. These are
//! synchronous helpers over bytes; async codecs live in the transport crates.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::jsonrpc::{Message, MessageError};

/// The largest message, in bytes, excluding the trailing newline, that a
/// sender may write and a receiver must accept: 16 MiB. Large enough for a
/// few base64 images in one prompt. Applies to every transport (a WebSocket
/// text frame too).
///
/// The server never emits a message over this limit. Responses and events
/// that could grow without bound stay under it: `session/subscribe` and
/// `session/items` return fewer turns (with `has_older: true`), items leave
/// out image data (fetch them in full with `session/item`), a replay that
/// would be too large becomes a snapshot, and tool content is truncated
/// when stored (`truncated: true`). Clients must not send larger messages
/// either; [`encode_line`] refuses them.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Why a message could not be framed or unframed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// The message is longer than [`MAX_MESSAGE_BYTES`].
    #[error("message of {len} bytes exceeds the {max} byte limit")]
    TooLarge {
        /// The message length in bytes, excluding the newline.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// The line is empty or only whitespace.
    #[error("empty line")]
    Empty,
    /// A newline appears inside the line (before its terminator).
    #[error("embedded newline in a framed message")]
    EmbeddedNewline,
    /// The line is not valid UTF-8.
    #[error("message is not valid UTF-8")]
    InvalidUtf8,
    /// The line is not valid JSON, or not the expected type.
    #[error("malformed JSON: {0}")]
    Json(String),
    /// The JSON is not a JSON-RPC message.
    #[error(transparent)]
    Message(#[from] MessageError),
}

/// Serialises `value` as one line: compact JSON followed by `\n`.
///
/// serde_json escapes control characters inside strings, so the output never
/// contains a raw newline before the terminator.
pub fn encode_line<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, FrameError> {
    let mut out = serde_json::to_vec(value).map_err(|e| FrameError::Json(e.to_string()))?;
    if out.len() > MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLarge {
            len: out.len(),
            max: MAX_MESSAGE_BYTES,
        });
    }
    out.push(b'\n');
    Ok(out)
}

/// Strips the terminator (`\n` or `\r\n`) and validates size and newlines.
fn unframe(line: &[u8]) -> Result<&[u8], FrameError> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.len() > MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLarge {
            len: line.len(),
            max: MAX_MESSAGE_BYTES,
        });
    }
    if line.contains(&b'\n') {
        return Err(FrameError::EmbeddedNewline);
    }
    if line.iter().all(u8::is_ascii_whitespace) {
        return Err(FrameError::Empty);
    }
    if std::str::from_utf8(line).is_err() {
        return Err(FrameError::InvalidUtf8);
    }
    Ok(line)
}

/// Parses one line (with or without its terminator) into a [`Message`].
pub fn decode_line(line: &[u8]) -> Result<Message, FrameError> {
    let body = unframe(line)?;
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| FrameError::Json(e.to_string()))?;
    Ok(Message::from_value(value)?)
}

/// Parses one line (with or without its terminator) into any type.
pub fn decode_line_as<T: DeserializeOwned>(line: &[u8]) -> Result<T, FrameError> {
    let body = unframe(line)?;
    serde_json::from_slice(body).map_err(|e| FrameError::Json(e.to_string()))
}
