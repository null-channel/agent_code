// @agentcode/protocol: TypeScript types for the agentcode protocol.
//
// Everything under ./generated is produced by `just gen` from the Rust types in
// crates/ac-protocol, which are the contract. Do not edit those files; change the
// Rust types and regenerate.
//
// Reading rules (docs/protocol.md section 5): ignore unknown fields, keep a `default`
// branch when switching on `kind` or `type` (open unions gain variants), and treat
// unknown enum strings as unknown rather than as errors. ./helpers.ts (hand-written) has
// type guards for unknown variants and the patch and delta helpers.

export * from "./generated/constants.js";
export * from "./generated/events.js";
export * from "./generated/methods.js";
export * from "./generated/types.js";
export * from "./helpers.js";
