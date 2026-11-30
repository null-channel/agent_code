//! `ac-telemetry`: Opt-in telemetry: counters, daily report, preview and local log.
//!
//! Off unless the user opts in. No free-form strings in reports.
//!
//! Owner: C10 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/metrics.md` section 2; `docs/architecture.md` section 11 (O3).
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-telemetry");
    }
}
