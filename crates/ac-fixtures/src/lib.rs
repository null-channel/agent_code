//! `ac-fixtures`: Builds the recorded protocol transcripts in `fixtures/` from typed builders, and provides a stdio replayer for client tests.
//!
//! Owner: F5 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/build-plan.md` section 3 (F5 and the phase 0 gate); `docs/clients.md` sections 2.8 and 3.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-fixtures");
    }
}
