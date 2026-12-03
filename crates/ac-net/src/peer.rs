//! Facts about the other end of a connection.

use std::net::SocketAddr;

/// Which transport a connection uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransportKind {
    /// A Unix domain socket, line framed.
    Unix,
    /// A WebSocket, one message per text frame.
    WebSocket,
    /// The process's own stdin and stdout, or any reader and writer pair,
    /// line framed.
    Stdio,
    /// The stdin and stdout of a child process (for example `ssh`), line
    /// framed.
    ChildProcess,
    /// An in-memory pair inside one process, line framed. For tests and
    /// in-process clients.
    Memory,
}

/// Facts about the peer, fixed when the connection is made.
///
/// The transport layer records these and decides nothing with them; the
/// server reads them to decide what the connection must prove (a token, an
/// allowed Origin).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PeerInfo {
    /// The transport.
    pub transport: TransportKind,
    /// The peer's network address (WebSocket only).
    pub remote_addr: Option<SocketAddr>,
    /// The `Origin` header of the WebSocket upgrade request, if any. A
    /// browser always sends one; a non-browser client usually does not.
    pub origin: Option<String>,
    /// Whether the connection is encrypted with TLS.
    pub tls: bool,
    /// Whether the peer is the same local user as this process: a Unix
    /// socket peer whose credentials are this user's (or root's), an
    /// in-memory peer, or this process's own stdio. Local clients on a
    /// trusted socket send no token (protocol.md section 3).
    pub trusted_local: bool,
    /// The peer's user id from the socket credentials (Unix socket server
    /// side only).
    pub peer_uid: Option<u32>,
}

impl PeerInfo {
    /// A peer with every optional fact absent.
    pub fn new(transport: TransportKind) -> Self {
        Self {
            transport,
            remote_addr: None,
            origin: None,
            tls: false,
            trusted_local: false,
            peer_uid: None,
        }
    }

    /// The peer of a reader and writer pair such as this process's stdin and
    /// stdout: as trusted as the process's own user.
    pub fn stdio() -> Self {
        Self {
            trusted_local: true,
            ..Self::new(TransportKind::Stdio)
        }
    }

    /// The peer of a child process transport. Not marked trusted: the child
    /// may relay to another machine (SSH).
    pub fn child_process() -> Self {
        Self::new(TransportKind::ChildProcess)
    }

    /// The peer of an in-memory pair.
    pub fn memory() -> Self {
        Self {
            trusted_local: true,
            ..Self::new(TransportKind::Memory)
        }
    }

    /// Builder: set `trusted_local`.
    #[must_use]
    pub fn with_trusted_local(mut self, trusted: bool) -> Self {
        self.trusted_local = trusted;
        self
    }
}
