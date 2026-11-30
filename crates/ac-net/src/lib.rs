//! `ac-net`: Transports (Unix socket, WebSocket, stdio) and the authentication handshake, shared by server and client.
//!
//! Owner: C2 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/protocol.md` sections 2 and 3; `docs/architecture.md` section 7.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-net");
    }
}
