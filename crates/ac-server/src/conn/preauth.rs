//! Bounds on a network peer until its `initialize` succeeds (security
//! review 1, SEC-A-2 and SEC-A-3).
//!
//! Before authenticating, a peer may call only `auth/pair/redeem` and
//! `initialize`, one after the other. So until then a connection that is
//! not trusted local takes messages of at most [`MESSAGE_BYTES`], holds at
//! most [`QUEUE`] of them waiting, and must authenticate within
//! [`crate::Limits::initialize_timeout`]. Anything more closes it. Trusted
//! local peers (the Unix socket, stdio) are not limited.
//!
//! The WebSocket transport applies its own, earlier limits (`ac-net`); these
//! hold for every transport and keep one connection's queue small whatever
//! the transport let through.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ac_protocol::Message;

/// The largest message an unauthenticated peer may send.
pub(crate) const MESSAGE_BYTES: usize = 64 * 1024;

/// Messages an unauthenticated peer may have waiting at once: one call and
/// the next.
pub(crate) const QUEUE: usize = 2;

/// Whether a connection's peer is authenticated, shared by the connection's
/// task (which sets it) and its incoming half (which applies the limits).
#[derive(Clone)]
pub(crate) struct AuthFlag(Arc<AtomicBool>);

impl AuthFlag {
    /// Trusted local peers start authenticated.
    pub(crate) fn new(trusted_local: bool) -> Self {
        Self(Arc::new(AtomicBool::new(trusted_local)))
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Counts encoded bytes and stops once past a limit, so measuring a huge
/// message costs no memory and little time.
struct Counter {
    n: usize,
    max: usize,
}

impl io::Write for Counter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.n = self.n.saturating_add(buf.len());
        if self.n > self.max {
            return Err(io::Error::other("over the limit"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Whether `msg` encodes to more than [`MESSAGE_BYTES`].
pub(crate) fn too_large(msg: &Message) -> bool {
    let mut c = Counter {
        n: 0,
        max: MESSAGE_BYTES,
    };
    serde_json::to_writer(&mut c, msg).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_protocol::{RpcId, RpcRequest};
    use serde_json::json;

    #[test]
    fn measures_without_building_the_text() {
        let small: Message =
            RpcRequest::new(RpcId::Number(1), "initialize", Some(json!({"a": 1}))).into();
        assert!(!too_large(&small));
        let big: Message = RpcRequest::new(
            RpcId::Number(1),
            "initialize",
            Some(json!({ "a": "x".repeat(MESSAGE_BYTES) })),
        )
        .into();
        assert!(too_large(&big));
    }
}
