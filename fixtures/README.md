# fixtures/

Recorded protocol transcripts used by client tests (the TypeScript reducer in
`packages/client`, the Neovim plugin, and end-to-end tests). Each transcript is
generated from typed Rust builders in `crates/ac-fixtures`, so it always
matches the schema, and is paired with the mock-driver script it represents.
Do not edit these files by hand.

- Owner: work package **F5**. Governed by `docs/build-plan.md` section 3 (F5
  and the phase 0 gate) and `docs/clients.md` sections 2.8 and 3.
- The phase 0 gate requires at least: a plain turn, a turn with a permission
  request, an interrupted turn, a reconnect with replay, a reconnect with
  snapshot.
