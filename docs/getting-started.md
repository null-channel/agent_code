# Getting started

Status: pre-alpha. The Neovim plugin, the server and the command-line program
work end to end against the scripted mock agent, with an automated suite that
drives the real binary from headless Neovim. The Codex and Claude agents are
detected as installed and ready, but no turn has been run against a real agent
yet, so expect rough edges on the first one. The fuller guide is in
[guide/](guide/).

## What you need

- Rust (the pinned toolchain installs itself through `rust-toolchain.toml`)
- Node 22 and pnpm, for the Claude agent's driver
- `just`, git 2.36 or newer, Neovim 0.11 or newer
- For the agents you want to use: Codex CLI and/or Claude Code, installed and
  signed in the way you normally use them

## Install

`agentcode` is one program: the server (`agentcode serve`), the command-line
client and the bridge that editors start. There is no separate server to
install. (The crate that builds it is named `ac-cli`.)

```sh
cd ~/code/agentcode
just install
```

This installs `agentcode` into cargo's bin directory (`~/.cargo/bin`), the
same as `cargo install --locked --path crates/ac-cli`, and builds the Claude
agent's driver (`drivers/claude/dist/main.mjs`), which the installed program
finds in this checkout. Run it again after pulling changes.

That is everything the Neovim plugin and the command line need. The desktop
app is installed separately (below), and brings its own copy of the program.

To run it from the checkout instead, `just build` builds
`target/release/agentcode`; link that into a directory on your `PATH`:

```sh
ln -s ~/code/agentcode/target/release/agentcode ~/.local/bin/agentcode
```

Check the result:

```sh
agentcode doctor
```

It reports git, Node, the Claude driver, whether a server is reachable, and
each agent's state. `agentcode agents` lists the agents you can pick.

## Neovim

With lazy.nvim:

```lua
{
  dir = "~/code/agentcode/clients/nvim",
  name = "agentcode.nvim",
  config = function()
    require("agentcode").setup({
      default_agent = "codex", -- or "claude"
    })
  end,
}
```

Without a plugin manager, or with one that only takes git addresses (such as
Neovim 0.12's built-in `vim.pack`), add the directory to the runtime path
yourself, anywhere in your configuration:

```lua
vim.opt.rtp:prepend(vim.fn.expand("~/code/agentcode/clients/nvim"))
require("agentcode").setup({
  default_agent = "codex", -- or "claude"
})
```

and make the manual reachable once with
`:helptags ~/code/agentcode/clients/nvim/doc`.

The plugin starts `agentcode connect --stdio`, which starts the server if it
is not running. There is nothing else to launch.

### A first session

1. Open Neovim in a project and run `:AgentCode`. A panel opens with the
   session above and the prompt below.
2. `:AgentCode new` starts a session with the default agent;
   `:AgentCode new claude` picks one.
3. Type in the prompt buffer. Send with `<CR>` in normal mode or `<C-s>` in
   any mode.
4. When the agent asks for permission, the request appears in the session
   buffer with its options and keys. `:AgentCode respond` answers it from any
   window.
5. `:AgentCode stop` interrupts the turn.

`:'<,'>AgentCode ask explain this` sends a selection as context.
`:AgentCode sessions` switches session. `:help agentcode` has the rest.

## The desktop app

A window like the web UI, connected to this computer's server with no port or
token. `just install` does not include it (it needs the WebKitGTK 4.1
development files to build). For your user, without root:

```sh
just install-desktop
```

which runs `clients/desktop/scripts/build-app.sh` and then
`clients/desktop/scripts/install.sh`.

Then start **agentcode** from your application launcher. It starts the server
with your login shell's environment, so the server finds the same `codex`,
`claude` and `node` your terminal does. It installs under
`~/.local/share/agentcode-desktop/` with its own copy of the `agentcode`
program; `~/.local/share/agentcode-desktop/uninstall.sh` removes exactly what
was installed. The first launch asks once whether to turn telemetry on, with
No as the default. Details are in `clients/desktop/README.md`.

## What the agents use

- **Codex** uses your existing `codex` sign-in.
- **Claude** runs the Claude Code you installed and uses whatever it is signed
  in with. agentcode has no Claude login and never reads Claude Code's
  credentials.
- **Native agents** call model APIs directly and need a provider and a default
  model in `~/.config/agentcode/config.toml`; see section 1 of
  [agents.md](agents.md) for the four lines it takes.

## Where things live

| What | Where |
|------|-------|
| Config | `~/.config/agentcode/config.toml` |
| Your agents | `~/.config/agentcode/agents/*.md` |
| A project's own agents (once trusted) | `.agentcode/config.toml` and `.agentcode/agents/*.md` in the project |
| Data (database, logs, worktrees) | `~/.local/share/agentcode/` |
| Socket | `$XDG_RUNTIME_DIR/agentcode/agentcode.sock` |

A project can carry its own agents in `.agentcode/`. They are ignored until
you trust the project: `agentcode projects config` shows what would be loaded,
and `agentcode projects trust` trusts it after showing the same and asking.

The server keeps running after Neovim exits. Stop it with
`pkill -f "agentcode serve"`, or run it under systemd with
`agentcode service install`.

## Telemetry

Off. Nothing is collected or sent unless you run `agentcode telemetry enable`.
`agentcode telemetry preview` shows exactly what a report would contain. See
[metrics.md](metrics.md).

## Trying it without a real agent

```sh
AGENTCODE_MOCK_DRIVER=1 agentcode serve
```

registers a scripted agent named `mock`. A prompt whose first line is
`script: permission`, `script: question`, `script: plan`, `script: diff` or
`script: slow` plays that scenario; any other prompt is echoed back.
