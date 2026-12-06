# AGENTS.md

Instructions for every builder working in this repository. Read this first,
then the design sections your brief names.

## The project

`agentcode` (working name) is a coding-agent server that runs where your code
lives. One Rust daemon, `agentcode serve`, owns all state and runs all agents.
Thin clients attach to it over a Unix socket, WebSocket or stdio (including
stdio over SSH): a Neovim plugin, a React web UI, a Tauri desktop shell and a
CLI. They all speak one JSON-RPC 2.0 protocol whose Rust types in
`ac-protocol` are the contract; JSON Schema and TypeScript types are generated
from them.

The server drives agents through one `Driver` interface with four built-in
drivers: Codex (`codex app-server`), Claude (a TypeScript bridge on the
official Claude Agent SDK), any ACP agent, and a native Rust loop. Code outside
a driver compares drivers by capability, never by name. Sessions get optional
git worktrees and checkpoints, usage numbers are local, and telemetry is off
unless the user opts in. Everything is MIT-licensed. The design is in `docs/`;
start with `docs/architecture.md`.

## Repository map

```
Cargo.toml, Cargo.lock     Rust workspace (lints and shared dependency versions)
crates/ac-protocol/        wire types, JSON-RPC framing, schema and TS generation   [contract]
crates/ac-store/           SQLite persistence and migrations                        [contract]
crates/ac-driver-api/      Driver traits, capabilities, mock driver, conformance kit [contract]
crates/ac-fixtures/        builds the recorded transcripts; stdio replayer
crates/ac-driver-codex/    Codex via `codex app-server`
crates/ac-driver-ext/      host for out-of-process drivers (stdio driver protocol)
crates/ac-driver-acp/      any ACP agent
crates/ac-llm/             model providers for the native loop
crates/ac-tools/           built-in tools and MCP client
crates/ac-agent/           native loop, agent definitions, permission rules
crates/ac-workspace/       git worktrees, checkpoints, diffs, scoped file access
crates/ac-usage/           per-turn usage rows and rollups
crates/ac-telemetry/       opt-in telemetry
crates/ac-net/             transports and auth handshake
crates/ac-server/          hub, session actors, method dispatch
crates/ac-client/          Rust client library
crates/ac-cli/             the `agentcode` binary
drivers/claude/            TypeScript bridge on the Claude Agent SDK
packages/protocol/         generated TypeScript types                              [contract]
packages/client/           TypeScript client: WebSocket, reconnect, state reducer
packages/driver-sdk/       helper for writing a TypeScript driver
clients/nvim/              Lua plugin
clients/web/               React web app
clients/desktop/           Tauri v2 desktop shell
schema/                    generated JSON Schema (do not edit by hand)
fixtures/                  generated protocol transcripts (do not edit by hand)
scripts/                   repository scripts (driver-name lint, nvim smoke test)
justfile                   every check and generator; see Commands
docs/                      the design; read-only to builders
```

## Who owns what

Each work package owns its paths and writes nowhere else. From
`docs/build-plan.md` sections 3 to 5.

| Phase | Package | Owns |
|-------|---------|------|
| 0 | F1 | repo root, `justfile`, `scripts/`, `.github/`, `AGENTS.md` |
| 0 | F2 | `crates/ac-protocol`, `schema/`, `packages/protocol` |
| 0 | F3 | `crates/ac-driver-api` |
| 0 | F4 | `crates/ac-store` |
| 1 | F5 | `fixtures/`, `crates/ac-fixtures` (after C1) |
| 1 | C1 | `crates/ac-server` |
| 1 | C2 | `crates/ac-net` |
| 1 | C3 | `crates/ac-client` |
| 1 | C4 | `crates/ac-workspace` |
| 1 | C5 | `crates/ac-driver-codex` |
| 1 | C6 | `crates/ac-driver-ext` |
| 1 | C7 | `packages/driver-sdk`, `drivers/claude` |
| 1 | C8 | `crates/ac-driver-acp` |
| 1 | C9 | `crates/ac-usage` |
| 1 | C10 | `crates/ac-telemetry` |
| 1 | C11 | `crates/ac-llm` |
| 1 | C12 | `crates/ac-tools` |
| 1 | C13 | `packages/client` |
| 1 | C14 | `clients/nvim` (rpc, state, session and prompt buffers) |
| 2 | A1 | `crates/ac-server` (registry, wiring, config, serving the web UI) |
| 2 | A2 | `crates/ac-agent` |
| 2 | A3 | `crates/ac-cli` |
| 2 | A4 | `clients/nvim` (requests, review, pickers, usage, statusline, health) |
| 2 | A5 | `clients/web` shell: app frame, routing, connection, sidebar |
| 2 | A6 | `clients/web/src/features/` timeline directory |
| 2 | A7 | `clients/web/src/features/` composer and requests directory |
| 2 | A8 | `clients/web/src/features/` review, usage and settings directory |
| 2 | A9 | `clients/desktop` |

Shared files: adding a dependency to your own `Cargo.toml` or `package.json`
changes `Cargo.lock` or `pnpm-lock.yaml`; that is expected and the lead
resolves lockfile conflicts at merge. Do not edit the root `Cargo.toml`,
`package.json`, `pnpm-workspace.yaml`, `justfile` or other root files. Use a
version from `[workspace.dependencies]` (`serde = { workspace = true }`) when
one exists; otherwise add the dependency to your own manifest and list it in
your report. The TypeScript tool versions come from the `catalog:` in
`pnpm-workspace.yaml`.

## Rules

1. Write only inside the paths your package owns.
2. Do not edit `ac-protocol`, `ac-driver-api` or `ac-store`. Report the change
   you need.
3. Never branch on a driver or agent name outside that driver's crate. Use
   capabilities.
4. Keep modules under about 500 lines; split by responsibility. The reference
   projects' largest pain is single files of ten to eighteen thousand lines.
5. Library crates use typed errors. No `unwrap` or `expect` outside tests
   except on a stated invariant.
6. Tests make no network calls and call no real model or agent. Use the mock
   driver, fixtures and recorded transcripts.
7. Add no network destination. The server talks only to configured providers
   and agents.
8. No telemetry, analytics or crash reporting in any client.
9. For Anthropic API shapes, use the `claude-api` skill's reference files, not
   memory. For Codex, ACP and the Agent SDK, use the pinned versions and the
   documentation links in agents.md.
10. Everything here is MIT-licensed. Manifests say so, and a dependency must
    have a licence that can ship under it: MIT, MIT-0, BSD, 0BSD, ISC,
    Apache-2.0, Zlib, Unicode, Unlicense, or MPL-2.0 used as a library. No
    GPL, AGPL, LGPL or SSPL code. One exception: the Claude driver depends on
    `@anthropic-ai/claude-agent-sdk`, which is under Anthropic's own terms; it
    stays an ordinary npm dependency and is never vendored or bundled.
11. No hosted-service code in this repository: no telemetry receiver, no
    relay.
12. The Claude bridge follows the six rules in architecture.md, section 11,
    O1. It never reads, stores or forwards Claude credentials.
13. Finish by running `just check` for your package and reporting: what was
    built, what was not, what is stubbed, contract changes needed, and
    anything you could not verify.

How the tooling enforces some of these:

- Rule 3: `scripts/lint-driver-names.sh` fails on comparisons, match arms and
  `case` labels against `claude`, `codex`, `acp` or `native` outside driver
  code and tests. The only allowed exception is config code that maps a
  `driver = "..."` value to a driver; mark that line with
  `// lint:allow(driver-name)` (`-- lint:allow(driver-name)` in Lua).
- Rule 5: clippy denies `unwrap_used` and `expect_used`; `clippy.toml` allows
  them in tests. For a stated invariant, write
  `#[allow(clippy::expect_used, reason = "<the invariant>")]` on the smallest
  item. Helpers in `tests/*.rs` outside `#[test]` functions may need
  `#![allow(clippy::unwrap_used, clippy::expect_used)]` at the top of the file.
- `unsafe` code is forbidden workspace-wide. If you believe you need it, say
  so in your report instead.

Two things that pass in your own crate and then fail in the full build:

- **Never rely on JSON object key order.** When the whole workspace is built
  together, `serde_json` keeps keys in insertion order; when one crate is
  built alone it sorts them. `just check-crate` runs the second, `just check`
  the first. Wherever order matters (a hash or digest, a snapshot, a generated
  file, anything a cache keys on), sort the keys yourself, and make sure your
  tests pass both ways.
- **Cargo features are unified across the workspace.** A feature another crate
  turns on for a shared dependency is on for you too in the full build. Do not
  write code or tests that only work with a dependency's default features.

To stop a child process, stop its whole process group: a harness or a shell
starts children of its own, and killing only the process you spawned leaves
them running. `nix` and `process-wrap` are pinned in the workspace for this.

## Commands

All recipes work from any directory in the repository.

| Command | What it does |
|---------|--------------|
| `just check-crate <crate>` | fmt check, clippy with warnings denied, tests for one crate, plus the driver-name lint. Example: `just check-crate ac-store` |
| `just check-pkg <pkg>` | typecheck, Biome lint and format check, Vitest for one pnpm package, plus the driver-name lint. Example: `just check-pkg client` |
| `just check-nvim` | StyLua check and a headless load of `clients/nvim` |
| `just check` | everything, exactly as CI runs it |
| `just fmt` | format Rust, TypeScript/JSON and Lua |
| `just build` | build what a person runs: `target/release/agentcode` and the Claude driver |
| `just install` | install `agentcode` into cargo's bin directory (`cargo install --locked --path crates/ac-cli`) and build the Claude driver. The server, the CLI and the editors' bridge are this one binary |
| `just install-desktop` | build the desktop app and install it for your user (`clients/desktop/scripts/build-app.sh`, then `install.sh`); needs the WebKitGTK 4.1 development files |
| `just gen` / `just gen-check` | regenerate / verify `schema/`, `packages/protocol` and `fixtures/` (wired up by F2 and F5) |

Run the check for your own package while you work, and `just check` before
you report. A package is done when its checks pass on the merged tree, not
when its builder says so.

## Contract crates

`crates/ac-protocol` (with the generated `schema/` and `packages/protocol`),
`crates/ac-driver-api` and `crates/ac-store` are read-only to every builder
except their phase 0 owners (F2, F3, F4). If you need a change:

1. Do not edit the contract, and do not copy its types into your crate to
   change them.
2. Work around it inside your own paths if you can (an adapter, a local
   extension type, a `// CONTRACT:` comment where the change would plug in),
   or stub the affected part.
3. Describe the change under "Contract changes needed" in your final report:
   the crate, the exact type, method or table, the proposed signature or
   shape, why you need it, and what you did meanwhile.

The lead batches contract changes and applies them between phases, never
mid-phase.

## Final report

End every run with a report in this shape:

```
## Report: <work package ID> <short name>

Built:        what now exists and works, by area
Not built:    what the brief asked for that is missing, and why
Stubbed:      what exists but is a placeholder (and where)
Contract changes needed:
              crate, item, proposed shape, reason, workaround used (or "none")
Dependencies added:
              name, version, licence (or "none")
Could not verify:
              anything untested or assumed, and why
Check:        the exact command run (`just check-crate ...` / `just check`)
              and its result: pass, or which step failed
```
