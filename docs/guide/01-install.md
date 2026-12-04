# 1. Installing and building

agentcode is built from source. The result is one program, `agentcode`, plus
a small JavaScript program (the Claude driver) that the server runs with Node
when you use the Claude agent.

One program means just that: the server is `agentcode serve`, and the
command-line client and the bridge that editors start are the same binary.
There is no separate server to build or install. In the source tree the crate
that builds it is `crates/ac-cli`, whatever its name suggests.

## What you need

To build:

- **Rust**, through [rustup](https://rustup.rs). The repository pins the
  toolchain in `rust-toolchain.toml` (Rust 1.100.1 with rustfmt and clippy);
  rustup installs it the first time you build.
- **Node 22.12 or newer** and **pnpm**. The repository's `package.json` names
  the pnpm version it expects (`pnpm@12.23.0`).
- **[just](https://github.com/casey/just)**, which runs the build recipes.

To run:

- **git 2.36 or newer.** The server uses git for checkpoints (snapshots of
  your files before and after each turn) and for session worktrees. Without
  git, or in a directory that is not a git repository, sessions still work
  but there are no checkpoints, so nothing can be compared or reverted.
- **Node 18 or newer**, only if you use the Claude agent.
- The agents you want to use, installed and signed in the way you normally
  use them: the Codex CLI (`codex`) and Claude Code (`claude`). See
  [chapter 5](05-agents.md).
- **Neovim 0.11 or newer** for the Neovim plugin.

## Building

In the root of the source checkout:

```sh
just build
```

This installs the JavaScript dependencies exactly as locked
(`pnpm install --frozen-lockfile`, which needs the network the first time),
builds the release binary, and bundles the Claude driver. It ends with:

```
built target/release/agentcode and drivers/claude/dist/main.mjs
```

`just build-dev` does the same with an unoptimised (debug) binary in
`target/debug/agentcode`, which builds faster.

## Putting it on your PATH

Either install it with cargo:

```sh
just install
```

which is `cargo install --locked --path crates/ac-cli` followed by the Claude
driver's build. The program lands in cargo's bin directory (`~/.cargo/bin`).
It is a copy, so run `just install` again after pulling changes.

Or link the binary `just build` made into a directory on your `PATH`:

```sh
ln -s ~/code/agentcode/target/release/agentcode ~/.local/bin/agentcode
```

Do not copy it anywhere by hand. The program finds the Claude driver by
looking for `drivers/claude/dist/main.mjs` in the directories above its own
location (a link is followed to the real file), and in the checkout it was
built from, which is how an installed copy finds it. If you move the
checkout, point it at the driver explicitly with `bridge` in
`[drivers.claude]` ([chapter 4](04-configuration.md)) or the
`AGENTCODE_CLAUDE_BRIDGE` environment variable.

Check that it runs:

```sh
agentcode --version
```

```
agentcode 0.1.0
```

## Checking the install: `agentcode doctor`

```sh
agentcode doctor
```

`doctor` checks git, your configuration file, Node and the Claude driver, the
config, data and socket directories, whether a server is reachable, each
agent's install and sign-in state, and whether the current directory's
project has configuration of its own that is not trusted. A first run looks like this (paths
shortened):

```
CHECK          STATUS  DETAIL
git            ok      git version 2.56.1
config         ok      /home/you/.config/agentcode/config.toml
node           ok      v22.23.2 (for the Claude agent)
claude driver  ok      /home/you/code/agentcode/drivers/claude/dist/main.mjs (source checkout)
config dir     ok      /home/you/.config/agentcode (not created yet)
data dir       ok      /home/you/.local/share/agentcode (not created yet)
socket dir     ok      /run/user/1000/agentcode (not created yet)
server         ok      the local server at /run/user/1000/agentcode/agentcode.sock is reachable (version 0.1.0)
agent codex    ok      Codex (codex): available, version 0.144.4
agent claude   warn    Claude (claude): not installed; Claude is not installed: no `claude` program on PATH. Install it as described at https://code.claude.com/docs/en/setup, or set `path` in the agent's settings.
```

Each line is `ok`, `warn` or `FAIL`. A warning (an agent that is not
installed, no server reachable) does not fail the command; a `FAIL` line
makes it exit with status 1. `agentcode --json doctor` prints the same checks
as a JSON array of `{"check", "status", "detail"}` objects.

The config line names the file even when it does not exist yet: you do not
need one to start.

Run inside a project that carries its own agent configuration
(`.agentcode/`) you have not trusted, `doctor` adds a `project` warning
saying so; [chapter 10](10-project-trust.md) explains what to do about it.

Like most commands, `doctor` starts a server in the background when none is
running, so that it can check the agents. `agentcode --no-start doctor` checks
everything else and reports the server as a warning instead.

To see the agents you can pick:

```sh
agentcode agents
```

```
ID      NAME    DRIVER  ORIGIN    STATE      NOTES
codex   Codex   codex   built in  available
claude  Claude  claude  built in  available
```

## The server

You do not have to start the server yourself. The first command that needs
it (any of the commands in [chapter 3](03-cli.md) except `serve`, `models`
and `service`, or the Neovim plugin) starts `agentcode serve` in the
background. That server keeps running after the command or editor exits, and
writes its log to `~/.local/share/agentcode/server.log`.

It inherits the environment of whatever started it: its `PATH` decides which
`codex`, `claude` and `node` it finds, and variables such as
`ANTHROPIC_API_KEY` or `CLAUDE_CONFIG_DIR` reach the Claude agent only if they
were set there. Configuration is read once, when the server starts.

To run it in the foreground instead, with the log on your terminal:

```sh
agentcode serve
```

It prints `agentcode server ready` with the socket path, and stops cleanly on
Ctrl-C (SIGINT) or SIGTERM. A second server for the same socket refuses to
start:

```
agentcode: another server is already listening on /run/user/1000/agentcode/agentcode.sock
```

To stop a server that runs in the background:

```sh
agentcode stop
```

It stops in order: sessions are kept, and a turn that was running is recorded
as interrupted. The next command, editor or app that needs a server starts
one. (`stop` sends the server SIGTERM; its process id is also in a file next
to the socket, `agentcode.sock.pid`.)

### After an update

The server outlives whatever started it, so after you install a new version
the old server is still the one running, and what the new version's server
can do is not there until it is replaced.

- The desktop app replaces it by itself when it starts, if nothing is going
  on in it. If a turn is running or a request is waiting, the app leaves it
  and shows a notice with "Restart server".
- Otherwise run `agentcode stop --if-older`: it stops the server only when it
  was built before the program you run, and says so when it was not. Add
  `--if-idle` to leave a server that is busy.

### Running it as a user service

On Linux, `agentcode service install` writes a systemd user unit to
`~/.config/systemd/user/agentcode.service`, enables it, and tells you how to
start it:

```sh
agentcode service install
agentcode service start
agentcode service status
```

The unit runs `agentcode serve` with the `PATH` you had when you ran
`install`, so the service finds the same `codex`, `claude` and `node` you do.
Other environment variables are not copied into the unit. `agentcode service
install --print` shows the unit without installing it:

```
[Unit]
Description=agentcode server

[Service]
ExecStart=/home/you/code/agentcode/target/release/agentcode serve
Environment=PATH=/home/you/.local/bin:/usr/bin:/bin
Restart=on-failure
KillMode=mixed

[Install]
WantedBy=default.target
```

`agentcode service stop` stops it and `agentcode service uninstall` disables
and removes the unit. Under systemd the server logs to the journal
(`journalctl --user -u agentcode`). On macOS the same commands manage a
launchd agent (`~/Library/LaunchAgents/dev.agentcode.serve.plist`) that
writes its log to `server.log` in the data directory.

## Trying it without a real agent

The server has a scripted agent for tests and demos. Set
`AGENTCODE_MOCK_DRIVER=1` in the environment of the server (or start it with
`agentcode serve --mock`) and an agent named `mock` appears:

```sh
AGENTCODE_MOCK_DRIVER=1 agentcode serve
```

In another terminal, inside a git repository:

```sh
agentcode run --agent mock "hello there"
```

```
You said: hello there
```

A prompt whose first line is `script: <name>` plays a scenario instead. The
useful ones for trying things out:

| Prompt | What the mock agent does |
|--------|--------------------------|
| `script: permission` | asks for permission to run `rm -rf build` |
| `script: question` | asks which branch to use |
| `script: plan` | shows a plan whose steps complete |
| `script: diff` | shows an edit with a diff (it does not change your files) |
| `script: slow` | streams its reply slowly (about 15 seconds), so you can interrupt it |

Because a server started in the background inherits the environment of what
started it, `AGENTCODE_MOCK_DRIVER=1 agentcode run --agent mock "hi"` also
works when no server is running yet. A server that is already running without
it has no `mock` agent; stop it first.
