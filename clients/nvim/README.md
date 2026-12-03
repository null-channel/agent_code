# agentcode.nvim

Neovim client for the agentcode server. Lua, Neovim 0.11 or newer, developed
against 0.12. No required dependencies. Governed by `docs/clients.md`
section 2.

- Owners: work package **C14** (rpc, state, session and prompt buffers) in
  phase 1, then **A4** (review, pickers, usage, health, user events, vimdoc)
  in phase 2. See `docs/build-plan.md` and `AGENTS.md`.

## Use

```lua
require("agentcode").setup({
  bridge = { cmd = { "agentcode", "connect", "--stdio" } }, -- the default
  server = nil,          -- a servers.toml entry, passed as --server
  default_agent = nil,   -- asked for (or the only available one) when nil
  panel = { position = "right", width = 0.4, prompt_height = 8 },
})
vim.o.statusline = "%f %= %{v:lua.require'agentcode'.statusline()}"
```

| Command | Does |
|---------|------|
| `:AgentCode` | Toggle the panel (session buffer above, prompt below) |
| `:AgentCode new [agent]` | New session for the current working directory's project (added on the server when unknown) |
| `:AgentCode ask [text]` | Send a prompt; with a range the lines go along as a `selection` block. Without text the prompt opens with the selection attached |
| `:AgentCode stop` | Interrupt the running turn |
| `:AgentCode respond` | Answer the open request from any window (`vim.ui.select`, `vim.ui.input`) |
| `:AgentCode sessions` | Pick a session |
| `:AgentCode agent` | Pick the agent for new sessions |
| `:AgentCode connect [server]` | Restart the bridge with `--server <server>` (`local` or nothing for the local socket) |

Keys (all in `setup({ keys = ... })`, `false` disables one):

- Session buffer: `a` allow once, `s` allow for session, `A` always allow,
  `d` deny, `D` deny always (each bound only while an open request offers
  it), `r` answer interactively, `x` dismiss (declined), `gO` load older
  items, `<C-c>` stop. The request under the cursor is answered, else the
  oldest open one.
- Prompt buffer: `<CR>` (normal mode) and `<C-s>` (any mode) send,
  `<C-p>`/`<C-n>` step through the history, `<C-c>` stop.

## Layout

```
lua/agentcode/
  init.lua          setup() and the public API
  config.lua        defaults
  json.lua          wire JSON: nulls decode to nil, never vim.NIL
  rpc.lua           the bridge process: line framing, requests, timeouts, process group
  client.lua        the connection: initialize, queueing, bridge/status, resubscribe, restart
  state/            the reducer (no UI): init.lua, apply.lua
  session.lua       one session: subscribe, send, interrupt, respond, page back
  sessions.lua      the sessions held and the current one; create, pick, agents
  projects.lua      the project for a directory, added when unknown
  format.lua        usage numbers (crates/ac-usage/format-vectors.json)
  context.lua       content blocks from the editor (text, selection)
  statusline.lua    "agent · state · context · cost"
  commands.lua      :AgentCode subcommands (register more with commands.register)
  ui/render.lua     state to lines (pure)
  ui/session.lua    the session buffer: blocks with extmarks, coalesced redraws, folds
  ui/requests.lua   request keys, interactive answers, notifications
  ui/prompt.lua     the prompt buffer
  ui/panel.lua      window layout
plugin/agentcode.lua   the :AgentCode command
```

Where the next package plugs in: new subcommands with
`require("agentcode.commands").register(name, spec)`; more content blocks in
`context.lua`; session events through `session:on(event_type, fn)` (for
`User` autocommands); `vim.ui.select` calls in `sessions.lua` and
`ui/requests.lua` for picker integrations.

## Tests

```sh
clients/nvim/scripts/test            # the whole suite
clients/nvim/scripts/test reducer    # only tests whose name or file contains "reducer"
```

The script builds the fixture replayer (`cargo build -p ac-fixtures --bin
ac-fixtures-replay`) and runs `tests/run.lua` in headless Neovim with
`-u NONE`. Set `AC_FIXTURES_REPLAY` to use a replayer binary you built
yourself. Expected session-buffer text lives in `tests/expected/`; rewrite it
with `AGENTCODE_UPDATE_EXPECTED=1 clients/nvim/scripts/test render` and
review the diff.
