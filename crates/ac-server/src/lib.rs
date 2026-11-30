//! `ac-server`: The server: hub, session actors, method dispatch, subscriptions with replay and snapshot, request routing.
//!
//! Owner: C1 (phase 1), then A1 (phase 2) (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/architecture.md` section 6; `docs/protocol.md` sections 6 to 8.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-server");
    }
}
