# 9. Troubleshooting

Start with `agentcode doctor` ([chapter 1](01-install.md)). It checks most of
what can go wrong and says what it found. In Neovim, `:checkhealth agentcode`
does the same from the plugin's side.

Two facts explain many problems:

- **The server reads its configuration once, when it starts,** and checks the
  agents then. After changing `config.toml`, an agent file, or anything about
  an agent's installation, restart the server, or at least run
  `agentcode agents --probe`.
- **The server runs with the environment of whatever started it.** A server
  started by Neovim has Neovim's `PATH` and variables; one started by systemd
  has the `PATH` saved at `agentcode service install` and little else.

To restart a server that runs in the background:

```sh
kill "$(cat "$XDG_RUNTIME_DIR/agentcode/agentcode.sock.pid")"
```

The next command, or the next `:AgentCode` command in Neovim, starts a new
one. Under systemd, use `agentcode service stop` and `agentcode service start`.

The log of a server started in the background is
`~/.local/share/agentcode/server.log`. `AGENTCODE_LOG=debug` in the server's
environment makes it more detailed.

## The Claude driver is not built

`agentcode agents` shows the Claude agent as not installed, and
`agentcode doctor` says:

```
claude driver  warn    the Claude driver is not built: /home/you/code/agentcode/drivers/claude/dist/main.mjs does not exist; build it with `just build` in the agentcode source checkout, or set AGENTCODE_CLAUDE_BRIDGE or [drivers.claude] bridge to its main.mjs
```

Run `just build` in the source checkout. The server notices the built file
without a restart; run `agentcode agents --probe` to check again.

If the program was copied away from the checkout, or the checkout moved, the
path in the message shows where it looked. Point it at the file with
`bridge` in `[drivers.claude]` or with `AGENTCODE_CLAUDE_BRIDGE`
([chapter 4](04-configuration.md)).

If the driver is there but its dependencies are not, `doctor` says:

```
claude driver  warn    /home/you/code/agentcode/drivers/claude/dist/main.mjs (source checkout), but its SDK is missing at /home/you/code/agentcode/drivers/claude/node_modules/@anthropic-ai/claude-agent-sdk; run `pnpm install`
```

Run `just build` (which installs them) in the checkout.

If `node` is missing or too old, `doctor` warns on its `node` line; the
Claude agent needs Node 18 or newer. Set `[drivers.claude] node` to the
program when it is not on the server's `PATH`.

## An agent is not installed, though it is

```
claude  Claude  claude  not installed: Claude is not installed: no `claude` program on PATH. Insta…
codex   Codex   codex   not installed: Codex is not installed or not on PATH. Install it (for exam…
```

The server looks for `claude` and `codex` on **its own** `PATH`, which may
not be your shell's (see above). Either restart the server from a shell where
`which claude` finds it, reinstall the service from such a shell
(`agentcode service install`), or name the program in the agent's settings:

```toml
[agents.claude]
driver = "claude"
name = "Claude"
path = "/home/you/.local/bin/claude"

[agents.codex]
driver = "codex"
name = "Codex"
command = "/home/you/.local/bin/codex"
```

## An agent is not signed in

`agentcode agents` shows `not signed in`, and `doctor` says `installed, not
signed in`, followed by the agent's own advice:

```
Codex is not signed in. Run `codex login` in a terminal.
Claude is installed but not signed in. Run `claude` in a terminal and sign in there.
```

agentcode has no login of its own and never handles these credentials. Sign
in with the agent's own program, as the message says, then check again:

```sh
agentcode agents --probe
```

If Claude Code authenticates through an environment variable (an
`ANTHROPIC_API_KEY`, or the Bedrock, Vertex or Foundry switches), that
variable must be in the server's environment: restart the server from a
shell where it is set.

## The server cannot be reached, or will not start

**A socket left behind by a crashed server** needs no action: the next server
removes it when it starts. With `--no-start` a command does not start one and
says:

```
agentcode: cannot reach the local server at /run/user/1000/agentcode/agentcode.sock: transport error: no server is running at /run/user/1000/agentcode/agentcode.sock; start one with `agentcode serve`
```

**A server is already running** for that socket when you start
`agentcode serve` yourself:

```
agentcode: another server is already listening on /run/user/1000/agentcode/agentcode.sock
```

Use the running one, or stop it first.

**The socket's directory is unsafe.** The server and the clients refuse a
socket directory that belongs to someone else or that others can write to:

```
agentcode: unsafe socket directory /run/user/1000/agentcode: it already exists with mode 777, which lets group or others write to it; remove their write permission or choose another socket path
agentcode: cannot reach the local server at /run/user/1000/agentcode/agentcode.sock: transport error: refusing to connect through unsafe directory /run/user/1000/agentcode: its mode 777 lets others write to it
```

Fix the directory's mode (`chmod 700 "$XDG_RUNTIME_DIR/agentcode"`) or remove
it and let the server create it again.

**The server exits during start.** A command that started it shows the end of
the log:

```
agentcode: cannot reach the local server at /run/user/1000/agentcode/agentcode.sock: transport error: the server exited during start (exit status: 1); see /home/you/.local/share/agentcode/server.log:
  agentcode: /home/you/.config/agentcode/config.toml: unknown key `server.nmae`
```

Usually this is a mistake in `config.toml`; the message names the file and
the key ([chapter 4](04-configuration.md)).

**The `mock` agent is missing** although you set `AGENTCODE_MOCK_DRIVER=1`:
a server was already running without it. Stop it, and run the command again
with the variable set.

## The project is not a git repository

Sessions work, but the server takes no checkpoints, so:

- `agentcode projects` shows `no` in the `GIT` column;
- in Neovim, changed files do not go to the quickfix list, `:AgentCode diff`
  has nothing to compare, and `:AgentCode revert` says
  `agentcode: nothing to revert: no turn has a checkpoint (is the project a git repository?)`;
- usage shows a dash (not reported) for files and lines changed.

Make the project a git repository with a first commit, then restart the
server; it decides whether a project has checkpoints when it first opens it,
and keeps that until it restarts:

```sh
git init
git add -A
git commit -m "Initial commit"
```

## git is too old

agentcode needs git 2.36 or newer for checkpoints. `agentcode doctor` shows
the version on its `git` line (`git version 2.30.2`, say) but does not flag
an old one. With an older git the server behaves as in a directory that is
not a repository (above): sessions work without checkpoints, and nothing can
be compared or reverted. Install a newer git, make sure it comes first on the
server's `PATH`, and restart the server.

## The native agent is missing or will not start

The built-in `native` agent is offered only when a provider is configured and
`[drivers.native] model` names one of its models. When a provider cannot be
set up, the server logs a warning at start and leaves the native agent out:

```
WARN [providers]: configuration error: provider anthropic: configuration error: environment variable ANTHROPIC_API_KEY is not set or is empty
WARN [drivers.native] model is set but no [providers] are configured; the native agent is not offered
```

Set the variable in the server's environment (or use `api_key = { file = ... }`)
and restart. A key file must be private; otherwise the warning ends with:

```
key file /home/you/.config/agentcode/anthropic.key is readable by group or others (mode 644); run `chmod 600` on it
```

An agent file for the native driver must name its model. Without one, a
session does not open:

```
agentcode: invalid params: no model: set `model` (provider/model) in the agent settings or the session config
```

Add `model: provider/model` to the file's front matter.

`agentcode doctor` may show such an agent as ready but add a note, even when
the file has a `model`:

```
agent tidy     ok      Tidy (native): installed and ready, version 0.1.0; no default model: set `model` in the agent settings
```

The note can be ignored: sessions use the file's model.

## Connecting to a remote server

```
agentcode: server ws://127.0.0.1:7433 refused the connection: a token is required
agentcode: server ws://127.0.0.1:7433 refused the connection: unknown token
```

Every WebSocket connection needs a valid token: create one on the server
machine with `agentcode token create` and give it to the client with
`--token-file`, `AGENTCODE_TOKEN` or `token_file` in `servers.toml`
([chapter 7](07-remote.md)).

```
agentcode: cannot reach server work: transport error: cannot reach wss://work.example.com:7433: TLS handshake failed: invalid peer certificate: ...
```

The client does not trust the server's certificate. For a self-signed
certificate, add its `fingerprint` to the server's entry in `servers.toml`;
for a private authority, add `ca_file`.
