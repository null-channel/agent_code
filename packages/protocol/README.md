# @agentcode/protocol

TypeScript types for the agentcode protocol, generated from the Rust types in
`crates/ac-protocol` (the contract) by `just gen`.

- `src/generated/types.ts`: every wire type. Tagged unions are discriminated
  unions on `kind` or `type`; optional fields are optional properties; open
  enums are `"a" | "b" | (string & {})`; ids are template literal types such
  as `` `ses_${string}` ``.
- `src/generated/methods.ts`: `ClientMethods`, `DriverMethods` and
  `Notifications` maps (name to params and result), plus the method tables as
  data.
- `src/generated/events.ts`: `SessionEvents` and `ServerEvents` (event type to
  `data`), plus the event table.
- `src/generated/constants.ts`: protocol versions, `MAX_MESSAGE_BYTES`,
  `ERROR_CODES`, and `OPEN_UNIONS` (the tag key and known tags of every open
  union).
- `src/helpers.ts` (hand-written, not generated): `applyItemPatch`,
  `applyItemDelta`, `applySessionPatch` and `isFinalItemStatus`, mirroring the
  client-side Rust helpers, and type guards (`isKnownEvent`, `isKnownItem`,
  `isKnownContentBlock`, `isKnownToolContent`, `isKnownRequest`,
  `isKnownResolution`, `isKnownTag`) with the `AnyEvent`, `AnyItem` and
  `UnknownVariant` types, so code handling unknown variants has a typed
  branch.

Required and optional: a property is required when the server always writes
it. In method params, every field with a default is optional
(`ClientParams<"session/list">` accepts `{}`).

Open unions gain variants within a protocol version: widen a value to its
`Any…` type and check it with the type guard before switching on `kind` or
`type`, and keep a `default` branch.

- Owner: work package **F2 (contract, read-only to other builders)** (see
  `docs/build-plan.md` and `AGENTS.md`).
- Governed by: `docs/protocol.md`; `docs/architecture.md` section 8 (D2).

Do not edit `src/generated/`; change the Rust types and run `just gen`.
Check this package with `just check-pkg @agentcode/protocol`.
