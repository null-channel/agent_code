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
to resubscribe. After a reconnect the bridge replays the editor's `initialize`
(with its token) itself, so the editor only has to resubscribe. A request sent
while the bridge is disconnected fails at once with error `-32000`. If the
server refuses the replayed `initialize` for a reason that will not heal (a
bad or expired token, a protocol mismatch), the bridge reports `disconnected`
with that reason and stops retrying.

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
  "server":{"id":"srv_...","name":"devbox","version":"0.1.0",
            "built_at":"2026-12-04T23:10:00.000Z"},
  "scopes":["read","operate"],
  "capabilities":{"workspace":{"checkpoints":true,"worktrees":true}}}}
```

`server.built_at` is when the server's program was built. Two builds of one
version differ in it, so a client that can start a server itself (the desktop
app, `agentcode stop --if-older`) can tell that the one running is older than
the program it would start. It is absent when the build does not say and on
servers from before the member; such a client treats absent as older.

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
  fields, new event types, new enum values and union members. A field added to
  an existing type within a version is always optional; a test in the contract
  crate fails if an existing type gains a required field.
- Every enum and tagged union on the wire is open. A reader keeps an unknown
  value as unknown instead of failing the message.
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
`itm_`, `req_`, `tok_`, `srv_`, `mch_`. Token secrets start with `act_`. Timestamps
are RFC 3339 UTC strings.

The examples below show the main fields. The complete, authoritative shape of
every type, method and event is in `crates/ac-protocol`, and in generated form
in `schema/` and `packages/protocol/src/generated/`. Fields the examples leave
out include `archived` and `error` on a session, `model` and `error` on a
turn, `created_at` and `resolved_at` on a request, per-model figures in
`usage.models`, and driver-defined keys under `config.options`.

### Project

```jsonc
{
  "id": "prj_...",
  "root": "/home/me/code/app",  // absolute
  "name": "app",
  "git": true,
  "created_at": "...",
  "trusted": true,             // absent when not trusted (project/trust)
  "local_config": true,        // absent when the root has no .agentcode/ files
  "archived": true,            // absent when not archived
  "position": 0,               // absent until the projects are arranged
  "remote": {"url": "git@github.com:me/app.git", "key": "github.com/me/app"},
                               // the origin remote; absent when there is none
  "machine_id": "mch_..."      // absent for a project on this server's own machine
}
```

`archived` leaves a project, with its sessions, out of what a person browses;
nothing is deleted. Clients filter on it: `project/list` returns archived
projects too. Adding its directory again or creating a session in it
unarchives it. `position` is the project's place among the projects, lowest
first; projects without one come after those with one, by name.
`project/list` returns projects in that order.

`remote` is the root's `origin` remote, worked out when the server answers.
`url` has any credentials removed. `key` identifies the repository whatever
form the URL has (`git@github.com:me/app.git` and
`https://github.com/me/app` both give `github.com/me/app`): projects with
the same key are checkouts of one repository, and a client shows them as
one project.

### Machine

A server can relay the servers on other computers
([machines-and-git.md](machines-and-git.md)): their projects and sessions
are listed beside its own, and calls for them are passed on. Each such
computer is a machine. The server's own computer is not one and has no id;
wherever a `machine_id` is optional, absent means here.

```jsonc
{
  "id": "mch_...",
  "name": "devbox",
  "target": {"ssh": {"host": "devbox", "command": null}},
  "status": "connected",       // connecting | connected | disconnected
  "detail": null,              // why it is not connected, when known
  "server": {"id": "srv_...", "name": "devbox", "version": "0.1.0"},
  "capabilities": {"workspace": {"checkpoints": true, "worktrees": true}},
  "created_at": "..."
}
```

A project on a machine carries its `machine_id`, and its `root` is a path
there. A session belongs to its project's machine. A call that names a
session or a project goes to the machine that has it; a call that takes
`machine_id` goes to that machine. While a machine is not connected, a call
for it fails with `unavailable` and its projects and sessions stay listed
as they were last seen.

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

`waiting` means at least one request is open, whether or not a turn is
running.

### Turn

```jsonc
{
  "id": "trn_...", "session_id": "ses_...", "index": 7,
  "status": "completed",       // running | completed | interrupted | failed
  "stop_reason": "end_turn",   // end_turn | interrupted | error | max_turns | refusal | other
  "started_at": "...", "completed_at": "...",
  "usage": { ... },
  "checkpoint": {"before": "...", "after": "..."},  // null when the project is not a git repo
  "rewound_at": null           // set when a revert removed this turn from the conversation
}
```

A rewound turn is kept, shown as undone, and still counted in usage; the agent
no longer sees it. Turn indexes are never reused.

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

The common fields above are the complete set for version 1; anything new goes
into a kind's own fields. `turn_id` is always present: an item that arrives
when no turn is running is attached to the most recent turn that has not been
rewound, so a client must accept `item.started` for a turn that has already
completed.

Tool content blocks:

| Type | Fields |
|------|--------|
| `text` | `text` |
| `diff` | `path`, `unified` (a unified diff), `added`, `removed` |
| `terminal` | `command`, `cwd`, `output`, `exit_code` |

Each also has `truncated`: true when the server shortened the block on
storing it, keeping the head and the tail. Truncated content cannot be fetched
in full; for a diff, `workspace/diff` returns the real thing.

Content blocks in a user message:

| Type | Fields |
|------|--------|
| `text` | `text` |
| `file` | `path`, optional `range` `{start_line, end_line}`. A reference; the agent reads the file. |
| `selection` | `path`, `range`, `text`. For unsaved editor content. |
| `image` | `media_type`, `data` (base64), `size` |
| `diagnostics` | `path`, `entries`: `[{line, severity, message, source}]` |

The server passes these blocks to the driver unchanged, and the driver turns
them into whatever its harness takes. A client sending an image includes
`data`; an input image without it is `invalid_params`. The server may leave
`data` out of an image when it sends items in
snapshots, replays, pages and events; `session/item` returns the item in full.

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
  "resolution": null,          // see below
  "resolved_by": null          // {"client": "agentcode.nvim"}
}
```

A `question` request carries `question.questions`: `[{id, header?, text,
options?, multi, allow_other, secret}]`, where each option is
`{id, label, description?}`.

A resolution is tagged by `type`:

| Type | Fields | Answers |
|------|--------|---------|
| `option` | `option_id`, `note?` | a permission request |
| `answers` | `answers`: question id to `{option_ids, text?}` | a question request |
| `declined` | `note?` | either: the person dismissed it. A permission is denied; a question gets no answer. |

The permission option list comes from the driver. Option kinds are
`allow_once`, `allow_session`, `allow_always`, `deny` and `deny_always`.
Clients render what they are given and do not assume every kind is present.

A request answered with `declined` is `resolved`; its resolution says it was
declined. A request that can no longer be answered (the agent withdrew it, the
turn ended, or the driver died) becomes `expired`.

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
`idempotency_key`. A key is unique across the server and remembered for at
least 24 hours. A repeat with the same key and method returns the first result
without acting again, which makes a retry after a reconnect safe. The same key
with a different method or different params is `invalid_params`.

| Method | Scope | Purpose |
|--------|-------|---------|
| `initialize` | none | Handshake and authentication. |
| `ping` | any | Liveness. |
| `server/info` | read | Version, data paths, enabled transports. |
| `server/subscribe`, `server/unsubscribe` | read | Start and stop the server-wide feed (section 7). |
| `agent/list` | read | Agents with driver, availability, models, config options, capabilities and origin. With a `project_id`, also that project's own agents when it is trusted. |
| `agent/probe` | read | Re-check one agent: installed, version, authenticated. A project's own agent needs `operate`; so does any probe that names a project on another machine. |
| `project/create` | operate | A project from a name (a new directory, with a git repository and, when asked, a new GitHub repository made with `gh`) or from a repository's URL (a clone). With a URL it returns the project that is already there instead of failing, so it is also how a client makes sure a repository is a project on a machine. Returns when the work is done. |
| `project/list`, `project/add`, `project/remove` | read / operate | Manage project roots. `project/list` returns every project, archived ones included, by position, then by name. `project/add` takes an absolute path, or `~` or a path beginning with `~/` for the home directory of the server's user (`$HOME` when the server started; `~name` is `invalid_params`); adding an archived project's directory unarchives it. |
| `project/update` | operate | `{project_id, archived?}`: archive or unarchive a project. Returns `{project}`. |
| `project/reorder` | operate | `{project_ids}`: the listed projects take positions 0, 1, 2… in that order; the others follow in the order they had, and get positions too. An unknown or repeated id is `invalid_params`. Returns `{projects}`: every project, in the new order. |
| `project/browse` | operate | `{path, limit?}`: directories on the server's machine for a path being typed, for adding a project. Changes nothing. `path` is absolute or begins with `~`; empty means `~/`. Up to the last `/` is the directory listed (`directory`, absolute); the rest is the beginning of a name, matched ignoring case unless it has a capital letter; names beginning with `.` only when it does. `entries: [{name, path, git}]` sorted by name, `limit` 50 by default and at most 200, `truncated` when there were more. A directory that does not exist or cannot be read gives no entries, not an error. Bounded: one call examines at most 10,000 directory entries and takes at most 2 seconds, and at most 4 listings read the disk at once; a listing cut short by any of these answers `truncated: true` (with no entries when the time ran out). |
| `project/config` | read | What trusting a project would load from its `.agentcode/` files, without loading anything, with a digest of exactly that. |
| `project/trust` | admin | Mark a project trusted or not. Its own agents, MCP servers and permission rules load only while it is trusted. With the preview's digest, the call is refused as a conflict if the files changed since. |
| `session/list` | read | Paged; filter by project and status. |
| `session/create` | operate | `{project_id, agent_id, workspace?, config?, title?}`. In an archived project, unarchives the project. |
| `session/get` | read | One session without its items. |
| `session/update` | operate | Title, archived flag. |
| `session/delete` | operate | Removes the session and its worktree, if any. |
| `session/fork` | operate | New session from a turn. Needs the `fork` capability. |
| `session/set_config` | operate | `{session_id, key, value}` for model, effort, permission mode, `auto_push` (push the session's work after every turn) and driver-defined options. |
| `session/subscribe` | read | Snapshot or replay, then live events (section 8). |
| `session/unsubscribe` | read | Stop receiving a session's events. |
| `session/items` | read | Page older items: `{session_id, before_item, limit}` or `{session_id, before_turn, limit}`. |
| `session/item` | read | One item in full, including image data: `{session_id, item_id}`. |
| `turn/start` | operate | `{session_id, input: [content blocks]}`. Error `-32004` if a turn is running. |
| `turn/steer` | operate | Add input to the running turn. Needs the `steer` capability. |
| `turn/interrupt` | operate | Ask the agent to stop. The turn ends with `stop_reason: interrupted`. |
| `request/respond` | operate | `{session_id, request_id, resolution}`. |
| `workspace/diff` | read | `{session_id, from?, to?}` where each is a turn id or `"start"` / `"now"`. Returns per-file diffs. |
| `workspace/revert` | operate | `{session_id, to_turn, paths?, files_only?}`. See agents.md for conversation rewind rules. |
| `workspace/status` | read | `{session_id, detail?}`: where the session's work stands against its project's remote: branch, uncommitted files, commits ahead and behind. With `detail`, also what a push would do, for a person to look over first: the files it would commit (`files`, at most 200) and the commits it would send (`commits`, newest first, at most 50; `unpushed` counts them). Nothing is fetched. |
| `workspace/push` | operate | `{session_id, message?}`: commit what the working directory holds and push its branch to `origin`. Nothing is forced. |
| `workspace/pull_request` | operate | `{session_id, title?, body?, draft?}`: push, then open a pull request on GitHub with `gh`, or return the one already open. |
| `machine/list` | read | The machines this server relays. |
| `machine/add`, `machine/remove` | admin | Relay another machine's server, reached over SSH, or stop relaying it. |
| `machine/connect` | operate | Try a machine that is not connected again now. |
| `fs/list`, `fs/read`, `fs/search` | read | Scoped to project and worktree roots. `fs/read` takes an optional `at` to read a file as it was at a checkpoint; a turn id there means the state after that turn. A path that escapes its root is `invalid_params`. |
| `usage/summary` | read | `{group_by, since?, until?, filter?}`; see metrics.md. |
| `usage/turns` | read | The per-turn rows behind a summary. |
| `telemetry/status`, `telemetry/preview`, `telemetry/log` | read | See metrics.md. |
| `telemetry/set` | admin | `{enabled}` |
| `telemetry/reset_id` | admin | Replace the random install id. |
| `auth/token/create`, `auth/token/list`, `auth/token/revoke` | admin | Manage tokens. |
| `auth/pair/start` | admin | Mint a one-time pairing code. |
| `auth/pair/redeem` | none | Exchange a code for a token. Allowed before `initialize`. |

Exact params and results for each method are in `schema/methods.json` and the
generated `ClientMethods` type.

`fs/*` is scoped to project and worktree roots; `project/browse` is not. It
lists directory names anywhere on the server's machine, so it needs the
`operate` scope, not `read`: a client with `operate` can already add any
directory as a project and then read it, so `project/browse` shows it nothing
it could not reach. Read-only clients cannot use it. While a read of a
directory has outlived its call (a network mount that does not answer), a
call for the same directory answers at once with no entries and `truncated`,
and starts no read.

"A turn" as a position means different things by method, so each says which:
`workspace/diff` takes `from` as the state before that turn and `to` as the
state after it; `workspace/revert` restores the state before `to_turn`, undoing
that turn and every later one; `session/fork` keeps the given turn and
everything before it. Without a turn, a fork starts from the latest completed
turn that has not been rewound; forking at a rewound turn is `invalid_state`.

## 7. Events

The server sends one notification method, `event`:

```json
{"jsonrpc":"2.0","method":"event","params":{
  "scope":"session","session_id":"ses_...","seq":413,
  "ts":"2026-11-29T22:41:07.120Z","type":"item.completed","data":{"item":{"...":"a full item"}}}}
```

Durable events carry `seq`, which increases by one per session with no gaps.
Ephemeral events carry no `seq` and are not stored.

Session scope:

| Type | Durable | Data |
|------|---------|------|
| `session.updated` | yes | changed session fields |
| `turn.started` | yes | `turn` |
| `turn.completed` | yes | `turn` with final usage and checkpoint |
| `turns.rewound` | yes | `{turn_ids, rewound_at}`: a revert removed these turns from the conversation |
| `item.started` | yes | `item` |
| `item.delta` | no | `{item_id, channel, text}`; append `text` to the channel. Channels: `text`, `output` |
| `item.updated` | no | `{item_id, patch}` where patch is `{status?, body?}`. A present `body` is the item's complete kind-specific fields, including text streamed so far; the client replaces the body and nothing else. Not stored: a reconnecting client gets in-progress items from `in_flight` |
| `item.completed` | yes | full `item`. A final status always arrives this way, never in `item.updated` |
| `request.opened` | yes | `request` |
| `request.resolved` | yes | `request`, now `resolved` or `expired` |
| `usage.updated` | no | live `usage` for the running turn |
| `rate_limit.updated` | no | the agent's rate-limit state; needs the `rate_limits` capability |
| `checkpoint.created` | yes | `{turn_id, position}` |
| `workspace.pushed` | yes | `{branch, commit?, pushed, automatic?, error?}`: the session's work was pushed, or a push failed |
| `sync.lost` | no | the client must resubscribe |

Server scope (after `server/subscribe`), all ephemeral:

| Type | Data |
|------|------|
| `session.created`, `session.changed`, `session.deleted` | session summary |
| `agent.changed` | agent availability |
| `machine.changed` | `{machine, removed}`. When a machine connects, stops being connected or is removed, the client lists projects and sessions again |
| `project.changed` | project, and an optional `reason`: `added`, `removed`, `trusted`, `untrusted`, `suspended` (a turn changed the project's own configuration), `suspended_unchecked`, `updated` (archived or unarchived), `reordered` (its position changed) |

## 8. Sync

`session/subscribe {session_id, after_seq?, window?}` returns one of:

```jsonc
{"mode": "replay",   "events": [ ... ], "in_flight": [ ... ], "last_seq": 413}
{"mode": "snapshot", "session": { ... }, "turns": [ ... ], "items": [ ... ],
 "requests": [ ... ], "in_flight": [ ... ], "last_seq": 413, "has_older": true}
```

- With `after_seq` inside the retained log, the server replays the missing
  durable events. An `after_seq` ahead of the server gets a snapshot.
- Otherwise it sends a snapshot of the most recent `window.turns` turns
  (default 50). Older items are paged with `session/items`.
- No message is ever larger than the frame limit (16 MiB). To stay under it,
  or under the client's `window.max_bytes`, the server returns fewer turns
  with `has_older: true`, leaves image data out of items, or answers with a
  snapshot where a replay would be too large.
- The oldest turn in a snapshot or a page may be partial, holding only its
  most recent items, so one very large turn can still be delivered. Whenever
  `has_older` is true the client pages further back with `session/items` and
  `before_item` set to the oldest item it holds.
- `in_flight` holds items still in progress with the text accumulated so far,
  so a client joining mid-stream shows the partial message and then applies
  deltas. An item appears in `items` or in `in_flight`, never both. Both modes
  carry it, because deltas are not stored: after a replay the client replaces
  its copy of each in-progress item with the one in `in_flight`, and deltas
  that arrive afterwards apply on top.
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
| -32008 | `unavailable` | What the call is for is on a machine that is not connected. `data.machine_id` names it. |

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
-> request/respond {request_id, resolution:{type:"option",option_id:"o1"}}
<- event request.resolved seq 407
<- event item.delta       (no seq) channel=output
<- event item.completed   seq 408
<- event item.started     seq 409  agent_message
<- event item.delta       (no seq) channel=text  ... many
<- event item.completed   seq 410
<- event checkpoint.created seq 411
<- event turn.completed   seq 412  usage, stop_reason=end_turn
```
