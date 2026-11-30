//! `ac-protocol`: Wire types, JSON-RPC framing, and JSON Schema and TypeScript generation for the agentcode protocol.
//!
//! The Rust types here are the contract; JSON Schema in `schema/` and the TypeScript types in `packages/protocol` are generated from them. Depends on nothing in the workspace.
//!
//! Owner: F2 (contract crate, read-only to other builders) (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/protocol.md` (all sections); `docs/architecture.md` sections 5 and 8 (D2, D3).
//!
//! This is a skeleton created by work package F1. It contains no logic yet.

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "ac-protocol");
    }
}
