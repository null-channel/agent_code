# ac-driver-acp

The agentcode driver for any agent that speaks the
[Agent Client Protocol](https://agentclientprotocol.com) over stdio. Driver
kind `acp`. The agentcode server is the ACP client.

## Versions

- Crate: [`agent-client-protocol`](https://crates.io/crates/agent-client-protocol)
  **5.6.1** (Apache-2.0), which pins `agent-client-protocol-schema` **1.22.0**.
- Protocol: **ACP version 1**. The driver sends `protocolVersion: 1` and
  refuses an agent that answers with any other version. This crate enables no
  `unstable_*` feature, so nothing from the protocol v2 preview is used.
  (`agent-client-protocol` 5.6.1 itself always turns on the schema crate's
  `unstable_proxy_chains`; the driver uses none of its types.)

The driver uses the crate's v1 message types (`agent_client_protocol::v1::schema`)
for everything it sends and reads. It does not use the crate's connection
engine: the session needs one ordered stream of everything the agent sends
(so a `session/prompt` response is never handled before the updates sent
ahead of it), exactly one `fatal` when the process dies, and tolerance for
update variants this version does not know. A small newline-delimited
JSON-RPC transport over the child's stdio (`src/rpc.rs`) gives that.

## Configuration

```toml
# ~/.config/agentcode/config.toml
[agents.gemini]
driver = "acp"
command = ["gemini", "--experimental-acp"]

[agents.mine]
driver = "acp"
command = ["python", "-m", "my_agent"]
env = { MY_AGENT_LOG = "debug" }          # extra environment
auth_method = "oauth"                      # authenticate method id to use
system_prompt = "replace"                  # or "append" (default)
permission_modes = { ask = "default", plan = "plan", full_access = "yolo" }
startup_timeout_secs = 60                  # initialize, authenticate, session setup
request_timeout_secs = 30                  # config changes
cancel_grace_secs = 10                     # wait for the agent to end a cancelled turn
```

`command` is required (a list, or one string split on whitespace). The agent
runs in the session's workspace directory.

## What the driver offers the agent

`initialize` advertises:

| Client capability | Value |
|-------------------|-------|
| `fs.readTextFile`, `fs.writeTextFile` | `true`, served through the session's `DriverHost` |
| `terminal` | `true`, served through the session's `DriverHost` |
| `elicitation.form` | `{}` (URL mode is not advertised) |
| `session.configOptions.boolean` | `{}` |

Host errors become JSON-RPC errors: a missing file or terminal is
`resource_not_found` (-32002), a path outside the workspace `invalid_params`,
anything else (including a host that refuses the service) `internal_error`.
Requests for any other method, extension methods included, get
`method_not_found`; unknown notifications are ignored.

## Opening a session

1. `initialize`.
2. `session/new` with the workspace as `cwd`, the MCP servers (stdio always;
   HTTP and SSE when the agent advertises them; others skipped) and the agent
   file's body as `systemPrompt` when the agent supports it.
   Resuming: `session/resume` when advertised, otherwise `session/load`
   (whose replayed history is dropped: the server already has it).
3. If that fails with `auth_required` (-32000), `authenticate` with the
   method named by `auth_method`, or the first method of type `agent` (the
   agent signs in by itself; no secret passes through agentcode), then
   retry once. With only `terminal` methods, `open` fails with
   `not_authenticated` and a message saying what to run.
4. The values in `OpenParams.config` that differ from the agent's are set.
5. `ready`, with the resume token `{"session_id": "..."}` when the agent can
   resume.

## Capabilities

Derived from `initialize` and the session's config, never assumed:

| Capability | From |
|------------|------|
| `resume` | `agentCapabilities.loadSession` or `sessionCapabilities.resume` |
| `images` | `promptCapabilities.image` |
| `system_prompt` | `append` when `sessionCapabilities.systemPrompt` is present; `replace` when the agent also supports override and `system_prompt = "replace"` |
| `mcp_passthrough` | `true` (stdio MCP servers are baseline ACP) |
| `questions` | `true` (form elicitation is advertised) |
| `usage` | `context_only`, or `per_turn` with the extension below |
| `cost` | `cumulative`: ACP reports the session's running cost; the driver subtracts |
| `config`, `permission_modes` | the agent's config options or modes (below) |
| `commands` | `available_commands_update` |
| `reasoning`, `plan` | declared with `config_changed` when the first thought chunk or plan arrives |
| `steer`, `fork`, `rewind`, `subagents`, `rate_limits` | not in stable ACP v1: `false`/`none` |

## Mapping

| ACP | agentcode |
|-----|-----------|
| `session/prompt` | `start_turn`; the response ends the turn |
| stop reason `end_turn`, `cancelled`, `refusal`, `max_turn_requests`, `max_tokens` | `end_turn`, `interrupted`, `refusal`, `max_turns`, `other`; an error response is `error` |
| `session/cancel` | `interrupt`; open requests are answered `cancelled` and withdrawn; after `cancel_grace_secs` without a response the driver ends the turn itself |
| `agent_message_chunk` | `agent_message` item; a new `messageId`, a thought or a tool call starts a new item |
| `agent_thought_chunk` | `reasoning` item (full) |
| `user_message_chunk` | ignored (the server records the user's messages) |
| `tool_call`, `tool_call_update` | `tool_call` item; `pending`/`in_progress` are in progress, `completed`/`failed` complete it |
| tool kinds `read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch` | the same; `switch_mode`, `other` and unknown kinds are `other` |
| tool content `content` / `diff` / `terminal` | `text` / `diff` (unified diff with line counts) / `terminal` (command, output, exit code; output streams while the call runs) |
| `plan` | one `plan` item per turn, updated and completed at the end |
| `available_commands_update` | `capabilities.commands` |
| `config_option_update`, `current_mode_update` | `config_changed` |
| `usage_update` | `usage`: context fill, per-turn cost |
| `session/request_permission` | `permission` request; option kinds `allow_once`, `allow_always`, `reject_once` (as `deny`), `reject_always` (as `deny_always`); a `declined` resolution picks the reject option |
| `elicitation/create` (form) | `question` request, one question per property; answers accept the form, `declined` declines it, an interrupt cancels it |
| `session/set_config_option` / `session/set_mode` | `set_config` |
| `session/close` | `close`, when advertised |

Unknown update variants, update fields that do not parse and unknown tool
content blocks are skipped, never fatal. A dead agent process is exactly one
`fatal` event (with its exit status and a bounded tail of its stderr,
labelled as what the agent printed); so is an agent that closes its input,
since nothing more can reach it. The agent's exit is noticed even while
something it started still holds its stdout. When the server drops the
session's event channel the driver stops the agent at once.

The agent runs as the leader of a process group of its own. Stopping it
(session dropped or closed, a failed open, the event channel dropped, a
probe finished) stops the whole group: `SIGTERM`, then `SIGKILL` two seconds
later, so shells, MCP servers and an agent started through `npx` or `sh -c`
are not left behind. An agent that exits by itself has the rest of its group
stopped too.

An image in the input without its data (left out of a stored item) is
refused with `invalid_params` rather than dropped.

### Config keys

An option of category `model` is `model`, `thought_level` is `effort`, and
`mode` (or the legacy session modes) is `mode`. Other options keep their ACP
id. Select values are the ACP value ids.

A permission mode is declared when the agent's mode selector offers a value
that enforces it: from `permission_modes` in the settings, or else this
table of common mode ids (first match wins):

| Permission mode | ACP mode ids |
|-----------------|--------------|
| `ask` | `ask`, `default` |
| `accept_edits` | `accept_edits`, `acceptEdits`, `autoEdit`, `auto_edit` |
| `plan` | `plan` |
| `auto` | `auto` |
| `full_access` | `full_access`, `fullAccess`, `bypassPermissions`, `yolo` |

## Extension for agent authors: per-turn token usage

Standard ACP reports context fill and cumulative cost but not per-turn token
counts. An agent can opt in to agentcode's per-turn usage by:

1. Declaring it in the `initialize` response, on the response or on
   `agentCapabilities`:

   ```json
   {"protocolVersion": 1, "agentCapabilities": {}, "_meta": {"agentcode": {"usage": "per_turn"}}}
   ```

   (An agent that sends the object below without declaring it is upgraded
   to `usage: per_turn` when the first one arrives.)

2. Sending the current turn's running token totals in `_meta.agentcode.usage`
   of a `usage_update`, and the final totals in the `session/prompt`
   response's `_meta`:

   ```json
   {"sessionUpdate": "usage_update", "used": 53000, "size": 200000,
    "cost": {"amount": 0.42, "currency": "USD"},
    "_meta": {"agentcode": {"usage": {"input": 1200, "output": 340, "cache_read": 51000, "cache_write": 0, "reasoning": 120}}}}
   ```

   Every member is optional; counts are for the current turn so far, never
   for the session and never increments.

Costs in a currency other than USD are not reported.

## Tests

`tests/` runs a scripted fake ACP agent in process over byte pipes. It
parses everything the driver sends with the crate's v1 types, so the wire
shapes are checked against the crate. The `ac-driver-api` conformance suite
runs against a full agent, a minimal agent and an agent with only
`session/load` and modes; other tests cover permission and elicitation round
trips, file and terminal delegation against a temporary directory,
cancellation (including an agent that ignores it), an agent that dies
mid-prompt, unknown updates and methods, authentication, resuming, and real
processes that are missing or exit at once. No real agent and no network.
