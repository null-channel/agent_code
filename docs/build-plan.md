# agentcode: build plan

Status: agreed 2026-11-29.

How the design in this directory gets built by many Opus 5.5 agents working
in parallel, with one lead session integrating.

## 1. How parallel building stays safe

1. **Contracts first.** `ac-protocol`, `ac-driver-api` and `ac-store` are
   written and reviewed before anything fans out. Every other package builds
   against them.
2. **One owner per directory.** Each work package owns a set of paths and
   writes nowhere else. Each builder works in its own git worktree.
3. **Contract crates are read-only to builders.** A builder that needs a
   contract change describes it in its final report. The lead applies contract
   changes between phases, never mid-phase.
4. **Nobody waits on a neighbour.** The mock driver and the recorded protocol
   fixtures let the server be built without real agents and the clients be
   built without a finished server.
5. **A package is done when its checks pass**, not when its builder says so.
   The lead runs the checks after merging.

## 2. Preflight

Approved by the project owner on 2026-11-29.

| Step | State |
|------|-------|
| `git init` and commit `docs/` | Done. Worktree isolation needs a repository with a commit. |
| `rust-toolchain.toml` pinning stable | Done: Rust 1.100.1 with rustfmt and clippy. The previous default was a nightly from April 2026. |
| Apache-2.0 `LICENSE` | Done. |
| Decisions O1, O2, O3, O5 in architecture.md | Settled. |
| Confirm `codex` (0.172.0) and `claude` (2.1.332) are signed in | Still to do, by the project owner, before the real-agent smoke tests in phase 3. |

Found on this machine: Node 22, pnpm 12, Neovim 0.12.6, `just`, ripgrep,
OpenSSH, WebKitGTK 4.1 (what Tauri needs on Linux).

## 3. Phase 0: foundation

Four agents, each reviewed before anything builds on its output. F1, then F2
(reviewed independently, then fixed), then F3 and F4 side by side. This is the
part that must be right.

| ID | Owns | Delivers |
|----|------|----------|
| F1 | repo root, `justfile`, CI scripts, `AGENTS.md` | Cargo and pnpm workspaces; empty crates and packages for every directory in the layout; `just check` (fmt, clippy with warnings denied, tests), `just gen`, `just gen-check`; the builder rules in section 7 written into `AGENTS.md` |
| F2 | `crates/ac-protocol`, `schema/`, `packages/protocol` | Every type in protocol.md; JSON-RPC framing; method and event tables as typed enums; JSON Schema and TypeScript generation with a drift check; round-trip tests |
| F3 | `crates/ac-driver-api` | `Driver`, `DriverSession`, `DriverHost`, `DriverEvent`, `Capabilities`; the scriptable mock driver; the conformance kit |
| F4 | `crates/ac-store` | Schema and migrations; typed queries for sessions, turns, items, requests, events, usage rows, tokens |

Gate: workspace builds, `just check` passes, the mock driver passes its own
conformance kit.

## 4. Phase 1: core, in parallel

Eleven builders at once (C11 was built early because it depends on no
contract). When they are merged, F5 records fixtures by running the real
server against mock-driver scripts, so the transcripts clients test against
are what the server actually sends. C13 and C14 then build the client cores
against those fixtures.

| ID | Owns | Delivers | Needs |
|----|------|----------|-------|
| F5 | `fixtures/`, `crates/ac-fixtures` | Protocol transcripts recorded from the server for at least: a plain turn, a permission request, a question, an interrupted turn, a reconnect with replay, a reconnect with snapshot, a rewind; a stdio replayer clients can test against | C1 F3 |

The builders:

| ID | Owns | Delivers | Needs |
|----|------|----------|-------|
| C1 | `crates/ac-server` | Hub, session actor, method dispatch, subscribe with replay and snapshot, request routing, backpressure. Tested with the mock driver over an in-memory transport. | F2 F3 F4 |
| C2 | `crates/ac-net` | Unix socket, WebSocket and stdio transports; framing; `initialize` handshake; tokens, scopes, pairing, Origin check, TLS | F2 F4 |
| C3 | `crates/ac-client` | Rust client: connect over any transport, reconnect, resubscribe, typed calls | F2 |
| C4 | `crates/ac-workspace` | Worktrees; checkpoints as hidden refs with a temporary index; diffs between checkpoints; revert; scoped `fs` read, list, search | F2 |
| C5 | `crates/ac-driver-codex` | Codex driver with vendored schema and recorded transcripts | F3 |
| C6 | `crates/ac-driver-ext` | Stdio driver host with crash restart | F2 F3 |
| C7 | `packages/driver-sdk`, `drivers/claude` | TypeScript helper for writing drivers; Claude bridge on the Agent SDK, speaking the stdio driver protocol | F2 |
| C8 | `crates/ac-driver-acp` | ACP v1 client driver; fs and terminal services; capability derivation | F3 |
| C9 | `crates/ac-usage` | Per-turn rows, rollups, cost estimation from the catalog, export | F2 F4 |
| C10 | `crates/ac-telemetry` | Counters, daily report, preview, log, the no-free-strings test, generated field docs | F4 |
| C11 | `crates/ac-llm` | Provider trait; Anthropic, OpenAI and compatible providers; model catalog. Tested against recorded HTTP, no live calls. | F2 |
| C12 | `crates/ac-tools` | Tool trait and built-in tools; MCP client | F2 |
| C13 | `packages/client` | TypeScript client and event reducer, tested against fixtures | F2 F5 |
| C14 | `clients/nvim` (rpc, state, session and prompt buffers) | Plugin core, tested against the fixture replayer | F2 F5 |

Gate: each package passes its checks in isolation; the lead merges, applies
any agreed contract changes, and the workspace passes `just check`.

## 5. Phase 2: assembly, in parallel

Nine builders.

| ID | Owns | Delivers | Needs |
|----|------|----------|-------|
| A1 | `crates/ac-server` | Driver registry from config, workspace, usage and telemetry wired into the session actor; agent files and config loading; serving the web UI's build output at `/` | C1 C4 C9 C10 |
| A2 | `crates/ac-agent` | Native loop, permission rules, compaction, subagents; passes the conformance kit | C11 C12 |
| A3 | `crates/ac-cli` | Every command in clients.md, including the bridge and `doctor` | C1 C2 C3 |
| A4 | `clients/nvim` (requests, review, pickers, usage, statusline, health) | The rest of the plugin | C14 |
| A5 | `clients/web` shell | App frame, routing, connection and server management, sidebar | C13 |
| A6 | `clients/web` timeline | Item rendering by kind, streaming, virtualisation | C13 |
| A7 | `clients/web` composer and requests | Prompt, mentions, pickers from capabilities, approval and question cards | C13 |
| A8 | `clients/web` review, usage, settings | Diff views, revert, usage pages, telemetry preview | C13 |
| A9 | `clients/desktop` | Tauri v2 shell | A5 |

A5 lands a frame with stable extension points first; A6 to A8 own separate
directories under `clients/web/src/features/`.

Gate: `agentcode serve` runs; Neovim and the web UI can each run a full
session against the mock driver.

## 6. Phase 3: integration and hardening

| ID | Work |
|----|------|
| H1 | End-to-end suite: scripted sessions through each transport, two clients on one session, reconnect during a stream, server restart with resume. Also checks that the real server, driven by each fixture's mock script, reproduces that fixture's transcript. |
| H2 | Headless Neovim end-to-end tests against a real server with the mock driver |
| H3 | Browser end-to-end tests for the web UI |
| H4 | Real-agent smoke tests for Codex, Claude and one ACP agent. Run by hand because they need credentials and spend money. |
| H5 | Independent review of each crate by a reviewer that did not write it, given the code and the design docs but not the builder's report |
| H6 | Security review of `ac-net`, token handling, scoped `fs`, and the permission rules |
| H7 | User documentation: install, first session, writing an agent, writing a driver, remote access, telemetry |

Review findings go back to a builder for the affected package; the lead
verifies each fix.

## 7. Rules given to every builder

Written into `AGENTS.md` in phase 0.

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
10. Everything here is Apache-2.0. Manifests say so, and a dependency must
    have a licence that can ship under it: MIT, BSD, ISC, Apache-2.0, Zlib,
    Unicode, or MPL-2.0 used as a library. No GPL, AGPL, LGPL or SSPL code.
11. No hosted-service code in this repository: no telemetry receiver, no
    relay.
12. The Claude bridge follows the six rules in architecture.md, section 11,
    O1. It never reads, stores or forwards Claude credentials.
13. Finish by running `just check` for your package and reporting: what was
    built, what was not, what is stubbed, contract changes needed, and
    anything you could not verify.

## 8. Orchestration

- Builders run on Opus 5.5 in isolated worktrees. The lead session writes the
  briefs, merges, runs the gates and decides contract changes.
- Each brief names the package's owned paths, the design sections that govern
  it, the contracts it builds against, its acceptance checks, and what is out
  of scope.
- Size: five agents in phase 0, fourteen in phase 1, nine in phase 2, then
  phase 3 with one reviewer per crate. On the order of fifty agent runs in
  total, before rework.
- Phases 1 and 2 are each one fan-out. A phase does not start until the
  previous gate passes on the merged tree.

## 9. Risks

| Risk | Mitigation |
|------|------------|
| A contract is wrong and fourteen builders discover it at once | Phase 0 is serial and reviewed; fixtures exercise the contract before fan-out; contract changes are batched between phases. |
| External surfaces move (Codex app-server, Agent SDK, ACP v2) | Pin versions; tolerate unknown fields; keep recorded transcripts so drift shows as a diff. |
| Builders produce code that passes its own tests and does not integrate | Gates run on the merged tree; phase 3 is end to end; reviewers are independent. |
| The native loop is the largest single piece | It is isolated behind the same driver interface and can slip to after M2 without blocking Claude, Codex or the clients. |
| WebKitGTK rendering problems in the desktop shell on Linux | The UI is served to any browser; the shell is kept thin enough to swap. |
