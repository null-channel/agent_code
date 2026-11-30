//! `ac-llm`: Model providers (Anthropic, OpenAI and compatible) and the model catalog for the native loop.
//!
//! Tests use recorded HTTP only; no live calls.
//!
//! Owner: C11 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` section 8.1.
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-llm");
    }
}
