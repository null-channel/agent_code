//! `ac-client`: Rust client library: connect over any transport, reconnect, resubscribe, typed calls.
//!
//! Used by the CLI bridge and the desktop shell.
//!
//! Owner: C3 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/protocol.md` sections 3 and 8; `docs/clients.md` section 5.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-client");
    }
}
