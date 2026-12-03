# agentcode: architecture

Status: design agreed with the project owner on 2026-11-29; decisions from the
review are in section 11. `agentcode` is a working name. Licensed Apache-2.0.

Companion documents:

- [protocol.md](protocol.md): the client/server wire protocol
- [agents.md](agents.md): drivers, agents, and the native agent loop
- [metrics.md](metrics.md): usage numbers and opt-in telemetry
- [clients.md](clients.md): Neovim plugin, web UI, desktop app, CLI
- [build-plan.md](build-plan.md): how the build is split across parallel builders

## 1. What this is

A coding-agent server that runs where your code lives, with thin clients that
attach to it from the same machine or over the network.

It is a crossover of two projects:

- From **opencode**: the client/server split, a background service every client
  attaches to, a configurable agent loop of its own, open model providers.
- From **T3 Code**: driving existing agent harnesses (Claude, Codex, anything
  that speaks ACP) behind one adapter interface, per-session worktrees and
  checkpoints, a desktop GUI.

What is new here: Neovim is a first-class client, usage numbers are local and
simple, and telemetry is off until someone turns it on and can be read before
it is sent.

## 2. Principles and what they force

| # | Principle | Design consequence |
|---|-----------|--------------------|
| 1 | Opt-in metrics | Telemetry is off by default, sent by the server only, at most one small report a day, previewable and logged locally. No analytics SDK in any client. See [metrics.md](metrics.md). |
| 2 | Easy-to-understand metrics | Six usage numbers with one-sentence definitions, the same in every client. Every total is a sum of per-turn rows you can list. |
| 3 | Server/client | One Rust daemon per user per machine. Clients reach it by Unix socket, WebSocket, or stdio (including stdio over SSH). All state lives on the server. |
| 4 | Framework for your own and others' agents | One `Driver` interface with four built-in drivers: Codex, Claude, ACP, native. Agents are files. See [agents.md](agents.md). |
| 5 | Hosted web service later | The protocol does not assume a direct socket and authenticates at the application layer, so a relay is one more transport. The web UI is already served by the server. The relay and anything else the project owner hosts is a separate project, not in this repository. |
| 6 | Built by a fleet of Opus 5.5 agents | Contract-first crates with exclusive ownership, a scriptable mock driver, and recorded protocol fixtures so builders do not block each other. See [build-plan.md](build-plan.md). |

## 3. System overview

```
 Neovim plugin (Lua)      Desktop app          Browser           CLI / scripts
        | stdio              | WebSocket          | WebSocket          | stdio
        v                    |                    |                    v
 agentcode connect --stdio   |                    |        agentcode connect --stdio
  (bridge: unix socket,      |                    |
   ws/wss, or ssh)           |                    |
        +--------------------+---------+----------+--------------------+
                                       v
+----------------------- agentcode serve (Rust daemon) -----------------------+
|  transports: unix socket | WebSocket | stdio      auth: fs perms | tokens   |
|-----------------------------------------------------------------------------|
|  hub --- session actor (one per live session) --- SQLite (state + event log)|
|               |              |              |                               |
|            driver        workspace        usage            telemetry        |
|               |       (worktrees,      (per-turn rows)      (opt-in)        |
|               |        checkpoints,                                         |
|               |        diffs, scoped fs)                                    |
+---------------+-------------------------------------------------------------+
       +--------+----------+------------------+------------------+
       v                   v                  v                  v
  codex driver       ext driver host      acp driver       native driver
       |                   |                  |                  |
 codex app-server    claude bridge       any ACP agent      ac-llm: Anthropic,
 (JSON-RPC, stdio)   (Node, official     (Gemini CLI,       OpenAI, compatible
                      Claude Agent SDK)   Goose, opencode,  ac-tools: read, edit,
                                          your own)         bash, grep, MCP
```

## 4. Vocabulary

| Term | Meaning |
|------|---------|
| Server | The `agentcode serve` daemon. Owns all state and runs all agents. |
| Client | Anything that speaks the protocol to a server: Neovim plugin, web UI, CLI. |
| Project | A root directory on the server's machine, usually a git repository. |
| Session | One conversation with one agent in one project. |
| Turn | One user prompt and everything the agent does until it stops. |
| Item | One thing inside a turn: a message, reasoning, a tool call, a plan, a notice. |
| Request | Something the agent is waiting on a person for: a permission or a question. |
| Driver | Code that knows how to run one kind of agent harness. |
| Agent | A selectable configuration: a driver plus its settings (model, prompt, permissions, env). |
| Checkpoint | A snapshot of the working tree taken at a turn boundary. |
| Usage | Local numbers about what agents consumed. Never leaves the server. |
| Telemetry | Anonymous counts about how the software is used. Off unless opted in. |

## 5. Repository layout

```
Cargo.toml                 Rust workspace
crates/
  ac-protocol/             wire types, JSON-RPC framing, schema and TS generation
  ac-store/                SQLite persistence and migrations
  ac-driver-api/           Driver traits, capabilities, mock driver, conformance kit
  ac-fixtures/             builds the recorded protocol transcripts; stdio replayer
  ac-driver-codex/         Codex via `codex app-server`
  ac-driver-ext/           host for out-of-process drivers (stdio driver protocol)
  ac-driver-acp/           any ACP agent
  ac-llm/                  model providers for the native loop
  ac-tools/                built-in tools and MCP client
  ac-agent/                native loop, agent definitions, permission rules
  ac-workspace/            git worktrees, checkpoints, diffs, scoped file access
  ac-usage/                per-turn usage rows and rollups
  ac-telemetry/            opt-in telemetry
  ac-net/                  transports and auth handshake, shared by server and client
  ac-server/               hub, session actors, method dispatch
  ac-client/               Rust client library (used by the CLI bridge and desktop shell)
  ac-cli/                  the `agentcode` binary
drivers/
  claude/                  TypeScript bridge on the Claude Agent SDK
packages/
  protocol/                generated TypeScript types
  client/                  TypeScript client: WebSocket, reconnect, state reducer
  driver-sdk/              helper for writing an out-of-process driver in TypeScript
clients/
  nvim/                    Lua plugin
  web/                     React app, served by the server and wrapped by the desktop app
  desktop/                 desktop shell
schema/                    generated JSON Schema for the protocol
fixtures/                  recorded protocol transcripts used by client tests
docs/
```

Dependency rule: `ac-protocol` depends on nothing in the workspace. Drivers
depend on `ac-driver-api` and `ac-protocol` only. Clients depend on generated
types only. Nothing outside a driver crate may branch on a driver's name; it
reads capabilities instead.

## 6. Runtime model

**Processes.** One `agentcode serve` daemon per user per machine, serving many
projects. Local clients find it at `$XDG_RUNTIME_DIR/agentcode/agentcode.sock`
and start it if it is not running. `agentcode service install` registers it as
a systemd user unit (launchd on macOS) for a stable environment.

**Session actor.** Each live session is one tokio task that owns the driver
session. It receives commands from clients, receives events from the driver,
and for each durable change does three things in order: apply to in-memory
state, commit to SQLite in one transaction, publish to subscribers. Nothing is
published that was not committed.

**Hub.** Tracks live sessions, routes commands to actors, and carries the
server-wide feed (session created, status changed, agent availability).

**Persistence.** One SQLite database (WAL mode) at
`$XDG_DATA_HOME/agentcode/agentcode.db`. The `session`, `turn`, `item` and
`request` tables are the truth. An `event` table holds the recent durable
event log per session so a reconnecting client can replay from a cursor; older
events are pruned because the tables already hold the result.

**A prompt's path.**

1. Client sends `turn/start`.
2. The actor records the user message item, takes a checkpoint, and calls the
   driver.
3. The driver emits events. Deltas are streamed to subscribers without being
   stored. Item completions, requests and turn completion are committed, then
   published with a sequence number.
4. If the agent needs approval, a request opens and the session waits. Any
   connected client with the right scope can answer it.
5. On turn completion the actor takes a checkpoint, writes one usage row, and
   publishes `turn.completed`.

## 7. Network and security

| Transport | Used by | Authentication |
|-----------|---------|----------------|
| Unix socket (mode 0600) | local bridge, desktop shell | file permissions |
| WebSocket on loopback | browser, desktop webview | token, always, plus Origin allowlist |
| WebSocket on other interfaces | remote clients | token, and TLS unless `--allow-plaintext` is given (for VPNs such as Tailscale or WireGuard) |
| stdio | editors, via the bridge | inherits the bridge's transport |
| stdio over SSH | `agentcode connect --ssh host` | SSH; no open port, no token |

Tokens are random, shown once, stored hashed, scoped (`read`, `operate`,
`admin`), named and revocable. `agentcode pair` prints a short-lived one-time
code that a client exchanges for a token. Tokens are sent in the first
protocol message, never in a URL.

No sandboxing in the first build: agents run as the server's user and are
constrained by permission modes and rules. This is stated in the user docs.

The server makes no network calls except to model providers and agents you
have configured. There is no automatic update check and no automatic model
catalog fetch; both are explicit commands.

## 8. Decisions and why

Evidence comes from reading opencode and T3 Code at their 2026-11-29 heads and
from the published docs for the Claude Agent SDK, Codex app-server and ACP.

**D1. Rust server, one binary.** `agentcode` is the daemon, the stdio bridge
and the CLI. Chosen by the project owner. It gives a single static binary for
always-on remote servers.

**D2. JSON-RPC 2.0 over interchangeable transports.** It is the same family as
LSP, MCP, ACP and Codex app-server, it is trivial to speak from Lua, and it
works over any byte stream. The Rust types in `ac-protocol` are the contract;
JSON Schema and TypeScript types are generated from them and checked for drift
in CI. opencode does the same with one typed contract feeding server, clients
and OpenAPI.

**D3. Session, turn, item; durable events with a sequence number, ephemeral
deltas without.** Both reference projects converged on this split. Clients
sync by snapshot plus cursor and must skip event types they do not know, which
lets clients and servers be upgraded independently.

**D4. Write-through session actors, not a command/event/outbox pipeline.** T3
Code's pipeline is rigorous and its orchestrator is a single 18,000-line file
with about 90 command types. We keep the two properties that matter (commit
before publish, idempotency keys on mutating calls) and skip the rest.

**D5. Requests are session state, not connection-bound calls.** An approval
opened while Neovim is attached can be answered from the desktop app. It
survives a client disconnect. T3 Code models approvals and questions as one
record type for the same reason.

**D6. Drivers sit at the harness level and are compared by capability, never
by name.** opencode wraps Claude Code as a model inside its own loop, which
fits awkwardly because Claude Code is a whole harness with its own tools. T3
Code states a "never check provider names" rule and still has about 31 such
checks. Here it is a lint.

**D7. Claude is driven by a small TypeScript bridge on the official Claude
Agent SDK.** The SDK exists for TypeScript and Python only. The bridge speaks
our stdio driver protocol to the Rust server. Node 18 or newer is needed only
if you use the Claude agent. The bridge runs the Claude Code the user
installed and never touches its credentials (section 11, O1). Rejected: speaking Claude Code's CLI stream
protocol directly from Rust (its control channel is not a documented public
interface), and going through an ACP adapter only (loses per-turn and
per-model token and cost accounting, and rate-limit events, which principle 2
needs).

**D8. Codex is driven through `codex app-server` over stdio, natively in
Rust.** It is the surface the Codex IDE extensions and desktop app use, and it
can emit its own JSON Schema for type generation.

**D9. ACP is the open door.** Any agent that speaks the Agent Client Protocol
plugs in with a three-line config entry. It is also the simplest way to write
your own agent in any language.

**D10. The native loop is Rust, talks HTTP directly to model providers, and
defines agents as markdown files.** Permissions are `{action, resource,
effect}` rules, as in current opencode, instead of per-agent tool lists.

**D11. Sessions work in place by default and can opt into a git worktree.**
In place suits Neovim, where you are editing the same tree. Checkpoints are
hidden git refs written with a temporary index, so they never touch your
index or branch.

**D12. Usage is local and always on; telemetry is opt-in and inspectable.**
opencode ships no product analytics. T3 Code ships opt-out analytics. We
ship opt-in.

**D13. TCP always needs a token, even on loopback.** Any local process or web
page can reach a loopback port. opencode likewise always requires a password.

**D14. SSH is a transport.** `agentcode connect --ssh host` runs the bridge on
the remote machine over SSH. Remote access with no listening port and no token
management.

**D15. The web UI is one React app.** The server serves it, the desktop shell
wraps it, and the future hosted service reuses it.

**D16. A project's own configuration loads only after a person trusts the
project.** A repository can carry agents and MCP servers in `.agentcode/`,
which means it can name programs for the server to run. They are ignored until
the project is marked trusted, which needs the admin scope and follows a
preview of exactly what would load. Trust is per project and stays until
revoked. See [agents.md](agents.md), section 9.

## 9. Not in the first build

- The hosted relay, the web service and the telemetry receiver. They are a
  separate project and never live in this repository. This repository is the
  open-source server and clients only.
- OS-level sandboxing of agent processes.
- Windows native support. Linux and macOS first; WSL works.
- Mobile clients.
- Pull request creation, issue trackers, scheduled tasks.
- A plugin system beyond agents, ACP and MCP.
- Voice, browser preview, multi-user accounts on one server.

## 10. Milestones

| Milestone | Outcome |
|-----------|---------|
| M0 Contracts | Protocol, driver API, store schema, mock driver, fixtures. |
| M1 Walking skeleton | Server with mock and Codex drivers; Neovim plugin can chat, approve, interrupt. |
| M2 Agents and review | Claude bridge, ACP driver, checkpoints, diff and revert, usage numbers. |
| M3 Native and GUI | Native loop with Anthropic, OpenAI and compatible providers; web UI; desktop app; telemetry. |
| M4 Remote polish | Tokens, pairing, TLS, SSH transport hardening, editor-aware file access, terminals. |
| Later | Hosted relay and web service. |

With a fleet, M1 to M3 are built in parallel after M0; the milestones describe
the order things become usable, not a serial schedule.

## 11. Decisions from review

Settled with the project owner on 2026-11-29 unless marked open.

**O1. Claude and subscriptions. Decided, with one confirmation open.** The
project owner wants to use their own Claude subscription the way T3 Code
allows, provided Anthropic is fine with it.

Anthropic's published policy (the Claude Code "Legal and compliance" page,
read 2026-11-29) says third-party developers may not offer Claude.ai login in
their own applications, may not route requests through subscription
credentials on behalf of their users, and may not collect, store or
intermediate Claude.ai credentials or session tokens. The Claude Code binary
must not be modified, and none of its authentication methods may be removed
or restricted. The same page says none of this prevents an end user from
signing in to the unmodified Claude Code binary with their own subscription.

The Claude agent is therefore built to these rules:

1. It runs the Claude Code the user installed, unmodified. agentcode does not
   ship, patch or wrap the binary.
2. Sign-in happens in Claude Code itself. agentcode has no Claude login
   screen, command or flow.
3. agentcode never reads, stores or forwards Claude credentials or session
   tokens, and offers no field to paste one into.
4. The environment is passed through and no authentication method is
   restricted. Whatever that Claude Code is signed in with (subscription, API
   key, Bedrock, Vertex, Foundry) is what gets used.
5. No account pooling and no automatic switching between accounts.
6. The product and its agent are never named "Claude Code".

Open: the same page says developers building products on the Agent SDK should
use API-key authentication, and the Agent SDK overview says offering
claude.ai login or rate limits needs prior approval. Whether a locally run
tool that drives the user's own signed-in install is covered is not stated
either way. Until Anthropic confirms (the page directs such questions to its
sales contact), user-facing text says only that the agent uses whatever your
Claude Code is signed in with, and does not advertise subscription support.
T3 Code works this way and says it stays within the terms; whether it has an
agreement was not verified.

**O2. Desktop shell. Decided: Tauri v2.** It fits a Rust server and is small.
On Linux it renders with WebKitGTK, and both reference projects ship Electron,
so the shell stays thin and the same UI is served to any browser as the
fallback.

**O3. Telemetry prompt. Decided: ask once.** `agentcode setup` and the first
desktop launch ask one time, with No as the default. Neovim never asks.

**O4. Neovim with a remote server. Open, not blocking.** The agent edits
files on the server's machine. In the first build the supported way to use
Neovim with a remote server is to run Neovim on that machine. Editor-aware
file access (M4) is the path to a local Neovim driving a remote server.

**O5. License. Decided: Apache-2.0** for everything in this repository, the
server and all clients. The telemetry receiver, the relay and any other
service the project owner runs are a separate project. If that project ever
runs Claude Code for other people, Anthropic's commercial terms for hosting
it apply there, not here.

**O6. Name. Open, not blocking.** `agentcode` is a placeholder used in crate
names (`ac-*`), the binary, and config paths.
