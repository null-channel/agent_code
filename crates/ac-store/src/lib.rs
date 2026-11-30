//! `ac-store`: SQLite persistence and migrations for sessions, turns, items, requests, events, usage rows and tokens.
//!
//! Owner: F4 (contract crate, read-only to other builders) (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/architecture.md` section 6 (Persistence); `docs/protocol.md` sections 5 and 8; `docs/metrics.md` section 1.3.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-store");
    }
}
