//! `ac-agent`: The native agent loop, agent definitions, permission rules, compaction and subagents.
//!
//! Behind the same driver interface as the other drivers; passes the conformance kit.
//!
//! Owner: A2 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` sections 5.4, 8, 9 and 10.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-agent");
    }
}
