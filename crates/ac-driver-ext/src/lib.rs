//! `ac-driver-ext`: Host for out-of-process drivers speaking the stdio driver protocol, with crash restart.
//!
//! Owner: C6 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` sections 5.2 and 6.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-driver-ext");
    }
}
