# agentcode.nvim

The Neovim client for the agentcode server: coding agents (Codex, Claude, any
ACP agent, the native loop) in a Neovim buffer, with approvals by key, review
in the quickfix list and diff mode, and usage numbers. Lua, Neovim 0.11 or
newer, developed against 0.12. No required dependencies; Telescope, fzf-lua or
snacks.nvim are used for pickers when installed. The full manual is
[`doc/agentcode.txt`](doc/agentcode.txt) (`:h agentcode`). Governed by
`docs/clients.md` section 2.

## Install

Build first, in the repository root:

```sh
just install    # agentcode into ~/.cargo/bin (server, CLI and bridge are one program), and the Claude driver
```

Or `just build` and put `target/release/agentcode` on your `PATH` (or name it
in `bridge.cmd` below). The plugin runs `agentcode connect --stdio`, which talks to the local
server and starts it when none runs.

With [lazy.nvim](https://github.com/folke/lazy.nvim), pointing at this
directory:

```lua
{
  dir = "~/code/agentcode/clients/nvim",
  cmd = "AgentCode",
  opts = {
    default_agent = "codex",
    -- bridge = { cmd = { "/path/to/agentcode", "connect", "--stdio" } },
    -- panel = { position = "right", width = 0.4 },
  },
}
```

Leave out `cmd = "AgentCode"` to load it at startup. With
`startup = { reopen = "ask" }` it then offers to reopen the project's last
session when a server is already running; that is off by default.

Without lazy.nvim (for example with Neovim 0.12's built-in `vim.pack`, which
only takes git addresses), add this directory to the runtime path yourself:

```lua
vim.opt.rtp:prepend(vim.fn.expand("~/code/agentcode/clients/nvim"))
require("agentcode").setup({ default_agent = "codex" })
```

and run `:helptags ~/code/agentcode/clients/nvim/doc` once for `:help agentcode`.

The statusline component:

```lua
vim.o.statusline = "%f %= %{v:lua.require'agentcode'.statusline()}"
```

## A first session

```vim
:cd ~/code/myproject
:checkhealth agentcode       " the binary, the server, the agents
:AgentCode new               " a session here; the panel opens
```

1. Type a prompt in the lower window, then `<CR>` in Normal mode or `<C-s>`
   anywhere. Typing `@` and part of a file name opens a menu of project files
   (`<C-n>` and `<C-y>` pick one); the file goes along as a reference.
2. The answer streams into the session buffer above. When the agent asks for
   permission, press `a` (allow once), `s` (for the session), `A` (always) or
   `d` (deny) in that buffer, or run `:AgentCode respond` from anywhere.
   Questions the agent asks while it keeps working stay above the prompt.
   Use `:AgentCode respond` to choose an option or type a reply before the
   turn ends.
3. When the turn changed files they are in the quickfix list (`:copen`) with
   their counts, and open buffers are reloaded. `:AgentCode diff` in a file
   shows it beside its version from before the turn; `:diffget` takes a hunk
   back. `:AgentCode revert` undoes whole turns after showing what changes.
4. `:AgentCode model`, `:AgentCode mode` and `:AgentCode effort` switch what
   the agent offers; `:AgentCode usage` shows tokens, cost, time, turns,
   changes and context; `:AgentCode sessions` picks another session.

A project can carry its own configuration (`.agentcode/config.toml`,
`.agentcode/agents/*.md`), which the server ignores until you trust the
project. When the panel opens in such a project the plugin says so once and
the panel header shows a marker; it never asks by itself. `:AgentCode
project` shows everything trusting it would load (each agent's driver and
command line, MCP servers, what replaces what, and problems first);
`:AgentCode trust` shows the same, permission rules that let an agent act
without asking first, and asks, No by default (once you have scrolled a
preview longer than its window to the end); the server then trusts exactly
what was shown, or nothing if a file changed in between; `:AgentCode untrust` withdraws it. A trusted
project's agents appear in the agent pickers marked `[project]`. See
`:h agentcode-trust`.

## Commands

| Command | Does |
|---------|------|
| `:AgentCode` | Toggle the panel (session buffer above, prompt below) |
| `:AgentCode new [agent] [on=<computer>]` | New session in the current directory's project; `on=` runs it on another computer the server relays, in that computer's checkout (cloned first when it has none) |
| `:[range]AgentCode ask [--diagnostics] [--quickfix] [text]` | Send a prompt, with the selection, diagnostics or quickfix list attached |
| `:AgentCode stop` | Interrupt the running turn |
| `:AgentCode respond` | Answer the open request from any window |
| `:AgentCode sessions [all\|manage]` | Pick from the latest five sessions. `all` includes older and archived sessions. `manage` renames, archives, restores, forks or deletes |
| `:AgentCode rename [title]`, `archive`, `delete`, `fork [turn]` | The current session |
| `:AgentCode agent` | Pick the agent for new sessions |
| `:AgentCode model`, `effort`, `mode` `[value]` | Switch among what the session offers; says when it takes effect |
| `:AgentCode config <key> [value]` | Any option the agent offers |
| `:AgentCode diff [turn\|--session\|--disk]` | The file in diff mode against a checkpoint |
| `:AgentCode revert [turn]` | Restore files to before a turn (shows what changes, asks) |
| `:AgentCode usage [7d\|30d\|all]` | Usage window; `<CR>` lists a total's turns |
| `:AgentCode attachments` | Remove what is attached to the next prompt |
| `:AgentCode telemetry [status\|preview\|log\|on\|off]` | The server's telemetry, shown in full |
| `:AgentCode project` | This project's trust and everything trusting it would load |
| `:AgentCode trust` | Show what trusting this project loads, ask (No by default), trust only if nothing changed meanwhile |
| `:AgentCode untrust` | Stop trusting this project's own configuration (asks first) |
| `:AgentCode push [message]` | Commit the session's changes and push its branch |
| `:AgentCode pr [title]` | Push, then open the branch's pull request (or find it); the address goes to the unnamed register |
| `:AgentCode autopush [on\|off]` | Push after every turn of the session |
| `:AgentCode connect [server]` | Switch server (`servers.toml` name) |

Keys, events (`User AgentCodeTurnStarted`, `AgentCodeTurnCompleted`,
`AgentCodeRequestOpened`, `AgentCodeFilesChanged`) and the Lua interface are
in `:h agentcode-keys`, `:h agentcode-events` and `:h agentcode-lua`.

## Layout

```
lua/agentcode/
  init.lua          setup() and the public API
  config.lua        defaults
  json.lua          wire JSON: nulls decode to nil, never vim.NIL
  rpc.lua           the bridge process: line framing, requests, timeouts, process group
  client.lua        the connection: initialize, queueing, bridge/status, resubscribe, retry
  probe.lua         a short-lived --no-start bridge (startup offer, :checkhealth)
  state/            the reducer (no UI): init.lua, apply.lua
  session.lua       one session: subscribe, send, interrupt, respond, set_config, page back
  sessions.lua      the sessions held and the current one; create, list, pick, agents
  handle.lua        the handle sessions.create returns before the session exists
  manage.lua        rename, archive, delete, fork, the manage picker
  feed.lua          the server-wide feed: live session summaries
  projects.lua      the project for a directory, added when unknown; projects by id
  machines.lua      the other computers the server relays; where a project or session is
  run_on.lua        :AgentCode new on=<computer>: the checkout there, cloned first if needed
  push.lua          :AgentCode push, pr, autopush; workspace.pushed
  events.lua        User autocommands
  switch.lua        model, effort, permission mode
  patch.lua         unified diffs: hunks, undoing a diff
  reload.lua        reloading changed buffers, marking unsaved ones
  startup.lua       the reopen offer
  telemetry.lua     :AgentCode telemetry
  trust/            trusting a project: state, notices, error messages (init.lua),
                    the preview text (preview.lua) and its permission rules (rules.lua),
                    trust/untrust/project (commands.lua)
  health.lua        :checkhealth agentcode
  format.lua        usage numbers (crates/ac-usage/format-vectors.json)
  context.lua       content blocks: text, selection, file, diagnostics, quickfix
  statusline.lua    "agent · model · state · context · cost", safe in any statusline
  commands.lua      :AgentCode subcommands (register more with commands.register)
  pickers/          vim.ui.select, or Telescope, fzf-lua, snacks.nvim when installed
  ui/render.lua     state to lines (pure)
  ui/session_layout.lua  session block order and redraw selection
  ui/session.lua    the session buffer: blocks with extmarks, coalesced redraws, folds
  ui/requests.lua   request keys, interactive answers, notifications
  ui/prompt.lua     the prompt buffer, attachments, history
  ui/complete.lua   @ file and / command completion
  ui/review.lua     changed files after a turn, quickfix
  ui/revert.lua     :AgentCode revert
  ui/remote.lua     a relayed session's changes as diff text, never its files here
  ui/diff.lua       the diff view
  ui/usage.lua      the usage window
  ui/panel.lua      window layout
  ui/window.lua     window options local to a buffer
plugin/agentcode.lua   the :AgentCode command
doc/agentcode.txt      the manual
```

## Tests

```sh
clients/nvim/scripts/test               # both suites
clients/nvim/scripts/test revert        # only tests whose name or file contains "revert"
AC_SUITE=unit clients/nvim/scripts/test # the unit and replayer suite only
AC_SUITE=real clients/nvim/scripts/test # the end-to-end suite only
```

The script builds what it needs (`cargo build -p ac-fixtures -p ac-cli`) and
runs headless Neovim with `-u NONE`.

- The unit suite (`tests/*_spec.lua`) uses the fixture replayer as the bridge,
  plus a small scripted bridge (`tests/fake_bridge.lua`) for reconnects at an
  exact moment. Expected session-buffer text lives in `tests/expected/`;
  rewrite it with `AGENTCODE_UPDATE_EXPECTED=1 clients/nvim/scripts/test render`
  and review the diff.
- The end-to-end suite (`tests/real/*_spec.lua`) drives the real `agentcode`
  binary with the scripted mock agent (`AGENTCODE_MOCK_DRIVER=1`). Each test
  gets fresh config, data and runtime directories, a temporary git repository
  as the project and a `PATH` holding only the binary and git; afterwards it
  stops the server the bridge started. A failing test prints the server's log.
  Set `AGENTCODE_BIN` to test another binary.
