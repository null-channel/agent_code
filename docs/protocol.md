# agentcode: client/server protocol

Status: agreed 2026-11-29. Protocol version 1.

The Rust types in `crates/ac-protocol` are the contract. This document
explains the design; where the two disagree, the crate wins and this document
gets fixed.

## 1. Goals

- One protocol for every client: Neovim, web, desktop, CLI, and later the
  hosted relay.
- Easy to speak from Lua and TypeScript with no code generation required.
- Several clients can attach to the same session at once and all see the same
  thing.
- A client can disconnect at any moment and catch up exactly.
- Clients and servers can be upgraded independently.

## 2. Transport and framing

Messages are JSON-RPC 2.0 objects, UTF-8.

| Transport | Framing |
|-----------|---------|
| stdio, Unix socket | one JSON object per line, `\n` terminated, no embedded newlines |
| WebSocket (`/ws`) | one JSON object per text frame |

The server also serves the web UI at `/` and an unauthenticated `/healthz`
that returns the protocol version and nothing else.

Both sides may send requests and notifications. In version 1 the server sends
only notifications; server-to-client requests are reserved for client
capabilities (section 9).

The stdio bridge (`agentcode connect --stdio`) adds one notification of its
own, `bridge/status {state}`, with state `connecting`, `connected` or
`disconnected`. It is not part of the server protocol; it tells an editor when
to resubscribe.

## 3. Connection lifecycle

The first message on any connection must be `initialize`. Anything else gets
error `-32001` and the connection is closed. The one exception is
`auth/pair/redeem`, which a client without a token calls first to get one.

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "protocol":1,
  "client":{"name":"agentcode.nvim","version":"0.1.0","kind":"editor"},
  "token":"act_...",
  "capabilities":{}}}

{"jsonrpc":"2.0","id":1,"result":{
  "protocol":1,
  "server":{"id":"srv_...","name":"devbox","version":"0.1.0"},
  "scopes":["read","operate"],
  "capabilities":{"workspace":{"checkpoints":true,"worktrees":true}}}}
```

`token` is omitted on a Unix socket. `client.kind` is one of `editor`, `web`,
`desktop`, `cli`, `other`. On WebSocket the server also checks the `Origin`
header against an allowlist.

Scopes:

| Scope | Allows |
|-------|--------|
| `read` | list, get, subscribe, diffs, usage |
| `operate` | create sessions, start and interrupt turns, answer requests, revert |
| `admin` | tokens, pairing, telemetry setting, agent and server configuration |

## 4. Versioning rules

- `protocol` is an integer. The server answers with the version it will speak,
  which is the lower of the two.
- Within a version, changes are additive only: new methods, new optional
  fields, new event types, new enum values in fields marked open.
- Clients must ignore unknown fields and skip unknown event types while still
  advancing their cursor.
- Features that may be absent are advertised in `capabilities`, never inferred
  from a version string.

## 5. Data model

JSON conventions, applied everywhere:

- Field names and enum values are `snake_case`.
- Tagged unions carry their tag in `kind` (items, requests) or `type` (content
  blocks, tool content, events).
- An absent optional field and an explicit `null` mean the same thing. Readers
  accept both. The server omits absent fields when writing; the `null`s in the
  examples below are there to show that a field exists.
- Enums marked open (item kind, tool kind, content block type, event type,
  notice code, stop reason) may gain values. A reader that meets an unknown
  value keeps going and treats it as unknown; it does not fail the message.
- Lists that can grow are paged: `{cursor?, limit?}` in, `{items,
  next_cursor?}` out.

Identifiers are opaque strings with a type prefix: `prj_`, `ses_`, `trn_`,
`itm_`, `req_`, `tok_`. Timestamps are RFC 3339 UTC strings.

### Session

```jsonc
{
  "id": "ses_...",
  "project_id": "prj_...",
  "agent_id": "claude",
  "title": "Fix flaky retry test",
  "status": "idle",            // idle | running | waiting | error | closed
  "workspace": {"mode": "in_place", "path": "/home/me/code/app"},
                               // or {"mode":"worktree","path":...,"branch":...,"base_ref":...}
  "config": {"model": "claude-opus-5-5", "effort": "high", "permission_mode": "ask"},
  "capabilities": { ... },     // the driver's capabilities for this session; see agents.md
  "usage": { ... },            // session totals; see Usage
  "last_seq": 412,
  "created_at": "...", "updated_at": "..."
}
```

`waiting` means at least one request is open.

### Turn

```jsonc
{
  "id": "trn_...", "session_id": "ses_...", "index": 7,
  "status": "completed",       // running | completed | interrupted | failed
  "stop_reason": "end_turn",   // end_turn | interrupted | error | max_turns | refusal | other
  "started_at": "...", "completed_at": "...",
  "usage": { ... },
  "checkpoint": {"before": "...", "after": "..."}   // null when the project is not a git repo
}
```

### Item

Common fields, then fields by `kind`.

```jsonc
{
  "id": "itm_...", "turn_id": "trn_...",
  "parent_id": null,           // set for items produced inside a subagent or nested tool call
  "kind": "tool_call",
  "status": "completed",       // in_progress | completed | failed | cancelled
  "created_at": "...", "completed_at": "..."
}
```

| Kind | Fields |
|------|--------|
| `user_message` | `content`: content blocks |
| `agent_message` | `text` |
| `reasoning` | `text`, `summarized`: bool |
| `tool_call` | `tool`: `{name, kind, title}`, `input`: any JSON, `content`: tool content blocks, `locations`: `[{path, line?}]` |
| `plan` | `entries`: `[{text, status}]` with status `pending`, `in_progress`, `completed` |
| `notice` | `level`, `code`, `text`. Codes include `compaction`, `retry`, `rate_limit`, `model_rerouted`, `files_reverted` |

`tool.kind` is one of `read`, `edit`, `delete`, `move`, `search`, `execute`,
`fetch`, `think`, `subagent`, `mcp`, `other`. Clients choose rendering from
`kind`, not from the tool's name.

Tool content blocks:

| Type | Fields |
|------|--------|
| `text` | `text` |
| `diff` | `path`, `unified` (a unified diff), `added`, `removed` |
| `terminal` | `command`, `cwd`, `output`, `exit_code` |

Content blocks in a user message:

| Type | Fields |
|------|--------|
| `text` | `text` |
| `file` | `path`, optional `range` `{start_line, end_line}`. A reference; the server reads it. |
| `selection` | `path`, `range`, `text`. For unsaved editor content. |
| `image` | `media_type`, `data` (base64) |
| `diagnostics` | `path`, `entries`: `[{line, severity, message, source}]` |

### Request

```jsonc
{
  "id": "req_...", "session_id": "ses_...", "turn_id": "trn_...",
  "item_id": "itm_...",        // the tool call this is about, if any
  "kind": "permission",        // permission | question
  "liveness": "live",          // live: lost if the driver process dies; resumable: survives
  "status": "open",            // open | resolved | expired
  "permission": {
    "title": "Run `cargo test -p ac-store`",
    "options": [
      {"id": "o1", "label": "Allow once",         "kind": "allow_once"},
      {"id": "o2", "label": "Allow for session",  "kind": "allow_session"},
      {"id": "o3", "label": "Always allow",       "kind": "allow_always"},
      {"id": "o4", "label": "Deny",               "kind": "deny"}
    ]
  },
  "resolution": null,          // {"option_id": "o1", "note"?: "..."} or {"answers": {...}}
  "resolved_by": null          // {"client": "agentcode.nvim"}
}
```

A `question` request carries `question.questions`: `[{id, text, options?,
multi, allow_other}]`, and is resolved with `answers` keyed by question id.

The option list comes from the driver. Clients render what they are given and
do not assume all four kinds are present.

### Usage

```jsonc
{
  "tokens": {"input": 18234, "output": 2210, "cache_read": 150112,
             "cache_write": 0, "reasoning": 640},   // any member may be null: not reported
  "cost": {"amount": 0.0421, "currency": "USD", "source": "reported"},
                                                    // source: reported | estimated; or null
  "billing": "metered",        // metered | subscription | unknown
  "context": {"used": 48211, "size": 1000000},      // or null
  "duration_ms": {"total": 81234, "working": 61234, "waiting": 20000},
  "tool_calls": 14,
  "changes": {"files": 3, "added": 41, "removed": 12}   // null when there are no checkpoints
}
```

Definitions of every member are in [metrics.md](metrics.md).

## 6. Methods

All are client-to-server requests. Mutating methods accept an optional
`idempotency_key`; a repeat with the same key returns the first result.

| Method | Scope | Purpose |
|--------|-------|---------|
| `initialize` | none | Handshake and authentication. |
| `ping` | any | Liveness. |
| `server/info` | read | Version, data paths, enabled transports. |
| `server/subscribe` | read | Start the server-wide feed (section 7). |
| `agent/list` | read | Agents with driver, availability, models, config options, capabilities. |
| `agent/probe` | read | Re-check one agent: installed, version, authenticated. |
| `project/list`, `project/add`, `project/remove` | read / operate | Manage project roots. |
| `session/list` | read | Paged; filter by project and status. |
| `session/create` | operate | `{project_id, agent_id, workspace?, config?, title?}` |
| `session/get` | read | One session without its items. |
| `session/update` | operate | Title, archived flag. |
| `session/delete` | operate | Removes the session and its worktree, if any. |
| `session/fork` | operate | New session from a turn. Needs the `fork` capability. |
| `session/set_config` | operate | `{session_id, key, value}` for model, effort, permission mode and driver-defined options. |
| `session/subscribe` | read | Snapshot or replay, then live events (section 8). |
| `session/unsubscribe` | read | Stop receiving a session's events. |
| `session/items` | read | Page older items: `{session_id, before_turn, limit}`. |
| `turn/start` | operate | `{session_id, input: [content blocks]}`. Error `-32004` if a turn is running. |
| `turn/steer` | operate | Add input to the running turn. Needs the `steer` capability. |
| `turn/interrupt` | operate | Ask the agent to stop. The turn ends with `stop_reason: interrupted`. |
| `request/respond` | operate | `{session_id, request_id, option_id}` or `{..., answers}`. |
| `workspace/diff` | read | `{session_id, from?, to?}` where each is a turn id or `"start"` / `"now"`. Returns per-file diffs. |
| `workspace/revert` | operate | `{session_id, to_turn, paths?, files_only?}`. See agents.md for conversation rewind rules. |
| `fs/list`, `fs/read`, `fs/search` | read | Scoped to project and worktree roots. |
| `usage/summary` | read | `{group_by, since?, until?, filter?}`; see metrics.md. |
| `usage/turns` | read | The per-turn rows behind a summary. |
| `telemetry/status`, `telemetry/preview`, `telemetry/log` | read | See metrics.md. |
| `telemetry/set` | admin | `{enabled}` |
| `auth/token/create`, `auth/token/list`, `auth/token/revoke` | admin | Manage tokens. |
| `auth/pair/start` | admin | Mint a one-time pairing code. |
| `auth/pair/redeem` | none | Exchange a code for a token. Allowed before `initialize`. |

## 7. Events

The server sends one notification method, `event`:

```json
{"jsonrpc":"2.0","method":"event","params":{
  "scope":"session","session_id":"ses_...","seq":413,
  "ts":"2026-11-29T22:41:07.120Z","type":"item.completed","data":{"item":{}}}}
```

Durable events carry `seq`, which increases by one per session with no gaps.
Ephemeral events carry no `seq` and are not stored.

Session scope:

| Type | Durable | Data |
|------|---------|------|
| `session.updated` | yes | changed session fields |
| `turn.started` | yes | `turn` |
| `turn.completed` | yes | `turn` with final usage and checkpoint |
| `item.started` | yes | `item` |
| `item.delta` | no | `{item_id, channel, text}`; append `text` to the channel. Channels: `text`, `output` |
| `item.updated` | yes | `{item_id, patch}`; replaces the named fields |
| `item.completed` | yes | full `item` |
| `request.opened` | yes | `request` |
| `request.resolved` | yes | `request` |
| `usage.updated` | no | live `usage` for the running turn |
| `checkpoint.created` | yes | `{turn_id, position}` |
| `sync.lost` | no | the client must resubscribe |

Server scope (after `server/subscribe`), all ephemeral:

| Type | Data |
|------|------|
| `session.created`, `session.changed`, `session.deleted` | session summary |
| `agent.changed` | agent availability |
| `project.changed` | project |

## 8. Sync

`session/subscribe {session_id, after_seq?, window?}` returns one of:

```jsonc
{"mode": "replay",   "events": [ ... ], "last_seq": 413}
{"mode": "snapshot", "session": { ... }, "turns": [ ... ], "items": [ ... ],
 "requests": [ ... ], "in_flight": [ ... ], "last_seq": 413, "has_older": true}
```

- With `after_seq` inside the retained log, the server replays the missing
  durable events.
- Otherwise it sends a snapshot of the most recent `window.turns` turns
  (default 50). Older items are paged with `session/items`.
- `in_flight` holds items still in progress with the text accumulated so far,
  so a client joining mid-stream shows the partial message and then applies
  deltas.
- After the response, live events follow with `seq > last_seq`.

Backpressure: each connection has a bounded queue. When it fills, deltas for
the same item and channel are merged. If durable events would be dropped, the
server sends `sync.lost` and discards the queue for that session; the client
resubscribes with its last `seq`. Nothing is dropped silently.

## 9. Client capabilities (reserved)

A client may advertise capabilities in `initialize` that let the server call
it. None are required in version 1; the names are reserved so the first
editor integrations do not need a protocol bump.

| Capability | Server may send |
|------------|-----------------|
| `editor.context` | `editor/context` to read selection, open buffers, diagnostics |
| `editor.fs` | `editor/read`, `editor/write` so reads see unsaved buffers and writes land in them |

## 10. Errors

Standard JSON-RPC codes, plus:

| Code | Name | Meaning |
|------|------|---------|
| -32001 | `unauthenticated` | Missing or bad token, or no `initialize`. |
| -32002 | `forbidden` | Token lacks the scope. |
| -32003 | `not_found` | Unknown id. |
| -32004 | `conflict` | For example a turn is already running. |
| -32005 | `unsupported` | The session's driver lacks the capability. `data.capability` names it. |
| -32006 | `driver_error` | The agent failed. `data.detail` carries its message. |
| -32007 | `invalid_state` | For example responding to a resolved request. |

## 11. A turn, end to end

```
-> turn/start {session_id, input:[{type:"text",text:"why does retry_test flake?"}]}
<- result {turn_id:"trn_8"}
<- event turn.started     seq 400
<- event item.started     seq 401  user_message
<- event item.completed   seq 402
<- event item.started     seq 403  tool_call  kind=search "grep retry_test"
<- event item.completed   seq 404
<- event item.started     seq 405  tool_call  kind=execute "cargo test retry_test"
<- event request.opened   seq 406  permission
-> request/respond {request_id, option_id:"o1"}
<- event request.resolved seq 407
<- event item.delta       (no seq) channel=output
<- event item.completed   seq 408
<- event item.started     seq 409  agent_message
<- event item.delta       (no seq) channel=text  ... many
<- event item.completed   seq 410
<- event checkpoint.created seq 411
<- event turn.completed   seq 412  usage, stop_reason=end_turn
```
