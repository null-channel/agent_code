# schema/

Generated JSON Schema for the agentcode protocol. Nothing in this directory
is written by hand.

| File | Contents |
|------|----------|
| `protocol.schema.json` | Every wire type (client protocol, stdio driver protocol, bridge notification) under `$defs`, keyed by Rust type name. JSON Schema 2020-12. |
| `methods.json` | Client methods (name, scope, mutating, allowed before `initialize`, params and result type names), driver methods, notifications, error codes. |
| `events.json` | Every event type with its scope, durability and data type name. |

Reading the schema:

- It describes what a conforming sender writes: optional fields are left
  out rather than written as `null`. Readers are more lenient: `null` equals
  absent, unknown fields are ignored.
- `"x-open-enum": true` marks an enum that may gain values; readers accept any
  string. `"x-open-union": "<tag>"` marks a tagged union that may gain
  variants; its member with `"x-unknown-variant": true` is the fallback.
- `"x-id-prefix"` gives an identifier's prefix (`ses_`, `trn_`, ...).

- Generated from the Rust types in `crates/ac-protocol` by `just gen`.
- `just gen-check` (part of `just check` and CI) fails if the files here do not
  match what the generator produces.
- Owner: work package **F2**. Governed by `docs/protocol.md` and
  `docs/architecture.md` section 8 (D2).
