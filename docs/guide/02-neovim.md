# 2. A first session in Neovim

The Neovim plugin lives in `clients/nvim` of the source checkout. It has its
own [README](../../clients/nvim/README.md) and a full manual,
[`clients/nvim/doc/agentcode.txt`](../../clients/nvim/doc/agentcode.txt)
(`:help agentcode`). This chapter walks through a first session; the manual is
the reference for every command, key and option.

The plugin needs Neovim 0.11 or newer and nothing else. It uses Telescope,
fzf-lua or snacks.nvim for pickers when one of them is installed, and
`vim.ui.select()` otherwise.

## Installing with lazy.nvim

Build agentcode first and put `agentcode` on your `PATH`
([chapter 1](01-install.md)). Then add the plugin from the checkout:

```lua
{
  dir = "~/code/agentcode/clients/nvim",
  cmd = "AgentCode",
  opts = {
    default_agent = "codex",
  },
}
```

`cmd = "AgentCode"` loads the plugin the first time you run `:AgentCode`.
`default_agent` is the agent new sessions use; leave it out and the plugin
asks (or takes the only available agent). If `agentcode` is not on Neovim's
`PATH`, name the program:

```lua
opts = {
  bridge = { cmd = { "/home/you/code/agentcode/target/release/agentcode", "connect", "--stdio" } },
},
```

Without a plugin manager:

```lua
vim.opt.runtimepath:append("~/code/agentcode/clients/nvim")
require("agentcode").setup({})
```

There is nothing else to start. The plugin runs `agentcode connect --stdio`
(the bridge), which talks to the local server and starts one in the
background when none is running.

## Checking it

```vim
:checkhealth agentcode
```

This reports the Neovim version, the `agentcode` binary and its version,
whether a server answers, and each agent's state. It never starts a server:
if none is running it says so and that the first `:AgentCode` command starts
one.

## A session

Open Neovim in a project. The project should be a git repository; otherwise
the agent still works, but the server takes no checkpoints, so the review
and revert steps below have nothing to show.

```vim
:cd ~/code/myproject
:AgentCode new
```

`:AgentCode new` starts a session with your default agent in the project of
the current directory (the server adds the directory as a project the first
time) and opens the panel. `:AgentCode new claude` picks the agent by its id;
`agentcode agents` lists the ids. `:AgentCode` alone toggles the panel.

The panel has two windows:

- **The session buffer**, above. It shows the conversation turn by turn: your
  messages, the agent's messages, its reasoning (folded), each tool call on
  one line with details in a fold, plans as checklists, and requests waiting
  for you. Its filetype is `markdown`.
- **The prompt buffer**, below. An ordinary buffer you type into. Its window
  bar shows where the prompt goes and what is attached to it.

By default the panel opens on the right, 40% of the width; `panel` in
`setup()` changes that.

## Prompting

Type in the prompt buffer and send with `<CR>` in Normal mode or `<C-s>` in
any mode. `<C-p>` and `<C-n>` go through earlier prompts. The answer streams
into the session buffer.

Context you can attach:

- `@` followed by part of a file name completes project files. A completed
  `@path` is sent as a reference that the agent reads itself.
- `:'<,'>AgentCode ask explain this` sends the selected lines with the text.
- `:AgentCode ask --diagnostics` attaches the current buffer's diagnostics,
  `:AgentCode ask --quickfix` the quickfix list.
- `/` at the start of the prompt completes the slash commands the agent
  offers.

Attachments are listed in the prompt's window bar; `ga` or
`:AgentCode attachments` removes them.

## Approvals

When the agent asks for permission, the request appears in the session
buffer with its options, the turn heading says `waiting for you`, and the
statusline (below) says `waiting (1 request)`. In the session buffer:

| Key | Answer |
|-----|--------|
| `a` | allow once |
| `s` | allow for the rest of the session |
| `A` | always allow |
| `d` | deny |
| `D` | always deny |
| `r` | answer interactively (for questions with choices or free text) |
| `x` | dismiss (decline) |

A key is bound only while an open request offers that kind of answer. From
any other window, `:AgentCode respond` answers the open request through a
picker. When the session is not on screen, a notification tells you a
request is waiting. If several editors are attached to one session, the
first answer wins and the others see it.

What gets asked depends on the agent's permission mode and, for agents on
the native driver, its permission rules ([chapter 5](05-agents.md)).

## Interrupting

`:AgentCode stop`, or `<C-c>` in the session or prompt buffer, interrupts the
running turn. The turn heading then says `interrupted`.

## Reviewing changes

After a turn that changed files (the server compares its checkpoints from
before and after the turn):

- The changed files go to the quickfix list, titled for example
  `Turn 1 changed 1 file (+1 -0)`, each with its first changed line and its
  added and removed counts. Open it with `:copen`.
- Open buffers of those files are reloaded. A buffer with unsaved changes is
  left alone and marked; `:AgentCode diff --disk` compares it with the file
  on disk.

`:AgentCode diff`, in one of the changed files, opens a tab page in diff mode:
on the left, read-only, the file as it was before the latest turn that
changed it; on the right, your working file. In the right-hand window
`:diffget` takes a hunk back to its old version; write the file to keep it.
`:tabclose` closes the view.

| Command | Compares |
|---------|----------|
| `:AgentCode diff` | before the latest turn that changed the file, with the file now |
| `:AgentCode diff 2` | before and after turn 2 |
| `:AgentCode diff --session` | the start of the session with the file now |
| `:AgentCode diff --disk` | the unsaved buffer with the file on disk |

## Reverting

`:AgentCode revert` asks which turn to go back to; `:AgentCode revert 2` goes
back to before turn 2. A revert undoes that turn and every later one. It first
shows what will change, for example:

```
revert to before Turn 2?
1 file will change: README.md (undoing +1 -0)
```

When the agent can rewind its conversation, you are also offered to undo the
turns in the conversation; otherwise only the files are restored. Undone
turns are marked `undone` in the session buffer, and changed buffers are
reloaded. A revert is refused while a turn is running: stop it first.

## Switching model, effort and mode

```vim
:AgentCode model
:AgentCode effort
:AgentCode mode
```

Each one offers exactly the values the session's agent lists, with the
current one marked; you can also give the value directly
(`:AgentCode mode plan`). The message afterwards says when the change takes
effect: now, from the next turn, or after the agent restarts. Switching to
`full_access` asks first. `:AgentCode config {key} {value}` sets any other
option the agent offers.

The permission modes are:

| Mode | Meaning |
|------|---------|
| `ask` | ask before edits and commands |
| `accept_edits` | edits are allowed, commands still ask |
| `plan` | read-only: the agent proposes and changes nothing |
| `auto` | the agent's own sandbox or classifier decides |
| `full_access` | no prompts |

Each agent offers only the modes it enforces itself; [chapter 5](05-agents.md)
lists them per agent.

## Sessions, usage and the statusline

- `:AgentCode sessions` picks another session (with its live status);
  `:AgentCode sessions all` includes archived ones and
  `:AgentCode sessions manage` renames, archives, forks or deletes.
- `:AgentCode usage` opens a window with the current session's numbers and
  totals by day, agent, model and project ([chapter 8](08-usage-and-telemetry.md)).
- The statusline component shows `agent · model · state · context · cost`:

  ```lua
  vim.o.statusline = "%f %= %{v:lua.require'agentcode'.statusline()}"
  ```

The server keeps the session when you quit Neovim. Open it again later with
`:AgentCode sessions`.

## Other computers and pushing

When your server reaches other computers, `:AgentCode new on=<computer>`
starts the session there, and `:AgentCode push`, `:AgentCode pr` and
`:AgentCode autopush on|off` push a session's work.
[Chapter 12](12-computers-and-git.md) has the whole picture.

## A project's own configuration

A repository can carry agents, MCP servers and permission rules of its own
in `.agentcode/`, which the server ignores until you trust the project
([chapter 10](10-project-trust.md)). When the panel opens in such a project
the plugin says so once, and the panel header shows
`project config not trusted (:AgentCode project)`. It never asks by itself.

| Command | Does |
|---------|------|
| `:AgentCode project` | Shows whether the project is trusted and everything trusting it would load. Asks nothing. |
| `:AgentCode trust` | Shows the same and asks, No by default. It trusts exactly what it showed: if a file changed since, nothing is trusted. |
| `:AgentCode untrust` | Asks, then stops trusting the project. |

A trusted project's agents appear in the agent pickers marked `[project]`.
The window lists the project's permission rules and each agent's own, those
that allow without asking first, and warns about an agent that defaults to
full access or auto. `:help agentcode-trust` describes the window in full.

## Trying it with the scripted agent

To try the plugin without a real agent, start Neovim with the mock driver in
its environment, so that the server the bridge starts has it:

```sh
AGENTCODE_MOCK_DRIVER=1 nvim
```

Then `:AgentCode new mock` and send `script: permission` to see an approval,
or `script: slow` to try interrupting. If a server was already running
without the variable, stop it first ([chapter 1](01-install.md)). The
plugin's own end-to-end tests drive exactly this setup.
