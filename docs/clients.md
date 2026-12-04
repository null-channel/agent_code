# agentcode: clients

Status: agreed 2026-11-29.

Clients are thin. They render server state and send commands. The agent loop,
permissions, checkpoints and storage are all on the server, so a second client
attached to the same session sees the same thing.

## 1. CLI and bridge (`ac-cli`)

One binary, `agentcode`.

| Command | Purpose |
|---------|---------|
| `serve` | Run the server. `--listen`, `--tls-cert`, `--tls-key`, `--allow-plaintext`, `--web` |
| `stop` | Stop the local server in order (sessions are kept). `--if-older`: only one built before this program; `--if-idle`: only when no turn runs and no request waits |
| `service install`, `start`, `stop`, `status` | Manage the systemd user unit or launchd agent |
| `connect --stdio` | The bridge: stdio on one side, a server on the other |
| `run "prompt"` | One turn without a UI; `--agent`, `--json` for scripts and CI |
| `sessions`, `agents`, `projects` | List things |
| `usage` | Usage tables and export |
| `telemetry` | Status, enable, disable, preview, log |
| `token`, `pair` | Create and revoke tokens; print a pairing code |
| `models refresh` | Update the model catalog on request |
| `doctor` | Check agents, Node for the Claude bridge, git, paths, permissions |

### The bridge

`agentcode connect --stdio` reads and writes line-delimited JSON-RPC and
forwards it to a server. Editors spawn it the way they spawn a language
server, so an editor plugin needs no networking code.

| Invocation | Reaches the server by |
|------------|-----------------------|
| `connect --stdio` | Local Unix socket. Starts the daemon if it is not running. |
| `connect --stdio --server work` | The entry named `work` in `~/.config/agentcode/servers.toml` |
| `connect --stdio --url wss://host:7433` | WebSocket, with the stored token |
| `connect --stdio --ssh host` | Runs `agentcode connect --stdio` on `host` over SSH |

The bridge holds the token, does TLS, and reconnects. It tells the editor
about connection state with a `bridge/status` notification so the plugin can
resubscribe after a reconnect. On reconnect the bridge replays the editor's
`initialize` itself, so resubscribing is all the plugin has to do.

```toml
# ~/.config/agentcode/servers.toml
[servers.work]
url = "wss://devbox.example:7433"
token_file = "~/.config/agentcode/tokens/work"

[servers.lab]
ssh = "lab"
```

## 2. Neovim plugin (`clients/nvim`)

The first client. Lua, Neovim 0.11 or newer, developed against 0.12. No
required dependencies; pickers and completion integrate with what is
installed.

### 2.1 Structure

```
lua/agentcode/
  init.lua          setup(), public API
  rpc.lua           spawn bridge, line framing, request/response, notifications
  state.lua         reducer over protocol events: sessions, turns, items, requests
  ui/session.lua    the session buffer
  ui/prompt.lua     the prompt buffer
  ui/requests.lua   approvals and questions
  ui/review.lua     changed files, diffs, revert
  ui/usage.lua      usage window
  context.lua       selection, buffer, diagnostics, quickfix as content blocks
  pickers/          vim.ui.select baseline; telescope, fzf-lua, snacks when present
  health.lua        :checkhealth agentcode
plugin/agentcode.lua   commands
```

`rpc.lua` uses `vim.system` to run the bridge and `vim.json` to decode.
`state.lua` has no UI code and is tested by feeding it recorded fixtures.

### 2.2 The session buffer

A scratch buffer, not modifiable, `filetype=markdown` so existing markdown
rendering plugins apply. Each item owns a line range tracked by an extmark.

- User and agent messages are plain markdown.
- Reasoning is folded by default.
- A tool call is one line: icon by tool kind, title, status. The fold under it
  holds input, output or diff.
- A plan renders as a checklist that updates in place.
- An open request renders inline with its options and buffer-local keys.

Streaming deltas are coalesced and flushed on a timer (about 30 times a
second) so a fast stream does not stall the editor.

### 2.3 Prompting and context

- `:AgentCode` toggles the panel (session buffer above, prompt buffer below).
- The prompt buffer is a normal buffer: write freely, send with `<C-s>` or
  `<CR>` in normal mode.
- `@` completes project files through `fs/search`. A completed path becomes a
  `file` content block, so the agent reads the file itself; the text is not
  pasted.
- `:'<,'>AgentCode ask` sends the selection as a `selection` block with path
  and line range.
- `:AgentCode ask --diagnostics` attaches diagnostics for the current buffer.
- The quickfix list can be attached as file references.

### 2.4 Approvals

When a request opens, the plugin notifies and marks the statusline. Answer
from the session buffer (`a` allow once, `s` allow for session, `A` always,
`d` deny; only the options the request offers are bound) or from anywhere
with `:AgentCode respond`, which uses `vim.ui.select`.

### 2.5 Review

After a turn that changed files:

- Changed files go to the quickfix list with added and removed counts.
- `:AgentCode diff` opens the file in Neovim's diff mode, checkpoint on the
  left and working file on the right. `:diffget` and `:diffput` revert
  individual hunks.
- `:AgentCode diff --session` shows changes since the session began.
- `:AgentCode revert` restores files to an earlier turn's checkpoint, after
  showing which files will change.

When the agent edits a file open in a buffer, the plugin runs `checktime` on
it. If the buffer has unsaved changes, the plugin does not reload; it flags
the buffer and offers a three-way diff. Editor-aware file access (reserved in
the protocol as `editor.fs`) removes this conflict later by routing the
agent's reads and writes through the buffer.

### 2.6 Commands and API

| Command | Does |
|---------|------|
| `:AgentCode` | Toggle the panel |
| `:AgentCode new [agent]` | New session in the current project |
| `:AgentCode sessions` | Pick a session |
| `:AgentCode ask [text]` | Send a prompt; with a range, include the selection |
| `:AgentCode stop` | Interrupt the running turn |
| `:AgentCode respond` | Answer the open request |
| `:AgentCode agent`, `model`, `mode` | Change agent, model, permission mode |
| `:AgentCode diff`, `revert` | Review |
| `:AgentCode usage` | Usage window |
| `:AgentCode connect [server]` | Switch server |
| `:AgentCode telemetry` | Status, preview, log |

For scripting:

```lua
local ac = require("agentcode")
ac.setup({ server = nil, default_agent = "codex", panel = { position = "right", width = 0.4 } })
ac.statusline()          -- "codex · working · 12% · $0.31"
local s = ac.sessions.create({ agent = "reviewer" })
s:send("review the staged diff")
s:on("turn.completed", function(turn) ... end)
```

`User` autocommands fire for `AgentCodeTurnStarted`, `AgentCodeTurnCompleted`,
`AgentCodeRequestOpened`, `AgentCodeFilesChanged`.

### 2.7 Remote servers

The agent edits files on the server's machine. In the first build, using
Neovim with a remote server means running Neovim on that machine (over SSH)
with the plugin talking to the local socket there. See O4 in
[architecture.md](architecture.md), section 11.

### 2.8 Tests

Headless Neovim runs the suite. `state.lua` and rendering are tested against
`fixtures/`. End-to-end tests start a real server with the mock driver and
drive the plugin through a scripted session.

## 3. Web UI (`clients/web`)

TypeScript, React, Vite, Tailwind. Served by the server at `/` and wrapped by
the desktop app. It is also the starting point for the hosted service.

It builds on `packages/client`, which owns the WebSocket, reconnect and
resubscribe, and the same event reducer the Neovim plugin implements in Lua.
The reducer is tested against the same fixtures, so both clients are held to
the same behaviour.

| Area | Contents |
|------|----------|
| Sidebar | Servers, projects, sessions with status; search |
| Timeline | Messages, reasoning, tool calls by kind, plans, notices; virtualised |
| Composer | Prompt, attachments, file mentions, agent, model, effort and mode pickers driven by capabilities |
| Requests | Approval and question cards; visible from any view when a session is waiting |
| Review | Per-turn and whole-session diffs; revert |
| Usage | The six numbers by day, agent, model, project; drill down to turns |
| Settings | Servers and tokens, agents and their availability, telemetry with preview and log |

Nothing in the UI checks an agent's name. Controls appear or hide from the
session's capabilities.

## 4. Desktop app (`clients/desktop`)

A thin shell around the web UI, built with Tauri v2.

- Ships the `agentcode` binary and makes sure the local server is running,
  and that it is not one an older version left behind: on its first connect
  it runs `agentcode stop --if-older --if-idle`, so an older server with
  nothing going on is replaced without a word; a busy one is left, with a
  notice and a "Restart server" button.
- Keeps the list of servers (local, WebSocket, SSH) and opens the UI against
  the chosen one.
- Native notifications when a session finishes or needs an answer.
- No auto-update check unless the user turns it on. No analytics.

The shell must stay small enough that swapping Tauri for Electron is a few
days of work.

## 5. What every client must do

1. Call `initialize`, then `server/subscribe` and `session/subscribe` as
   needed.
2. Keep the last `seq` per session and pass it as `after_seq` on reconnect.
3. Skip unknown event types and unknown item kinds without failing, showing a
   neutral placeholder for an unknown item.
4. Render from `tool.kind` and capabilities, never from names.
5. Show the six usage numbers with the names and labels in
   [metrics.md](metrics.md).
6. Contain no telemetry of its own.
