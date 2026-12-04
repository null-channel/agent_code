# 9. Troubleshooting

Start with `agentcode doctor` ([chapter 1](01-install.md)). It checks most of
what can go wrong and says what it found. In Neovim, `:checkhealth agentcode`
does the same from the plugin's side.

Two facts explain many problems:

- **The server reads your configuration once, when it starts,** and checks
  the agents then. After changing `config.toml`, an agent file in
  `~/.config/agentcode/agents/`, or anything about an agent's installation,
  restart the server, or at least run `agentcode agents --probe`. (A trusted
  project's own `.agentcode/` files are the exception: they are read again
  as they change. Your `[permissions]` rules are not: restart for those.)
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
claude  Claude  claude  built in  not installed: Claude is not installed: no `claude` program on PATH. Insta…
codex   Codex   codex   built in  not installed: Codex is not installed or not on PATH. Install it (for exam…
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

The desktop app starts the server with your login shell's environment, so
this should not happen there. Two cases remain: a server that was already
running keeps the environment it was started with (stop it with
`pkill -f "agentcode serve"` and open the app again), and when the app cannot
ask your shell it starts the server with its own environment and adds a line
saying why to `~/.local/share/agentcode/server.log`.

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

## Something new does not work after an update

The server keeps running across an update, so the one answering may be the
old version's: sessions are not named, a new button answers "method not
found", a setting is not there. `agentcode doctor` and Settings > About show
the server's version; two builds of one version differ in when they were
built.

```sh
agentcode stop --if-older
```

stops the server only when it was built before the program you just
installed, and the next command or app starts the new one. The desktop app
does this by itself when it starts, unless a turn is running; then it shows a
notice with "Restart server". See [chapter 1](01-install.md#after-an-update).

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

## A project's own agents are missing

The repository has agents in `.agentcode/agents/` or `.agentcode/config.toml`,
but `agentcode run --agent helper` says:

```
agentcode: no agent `helper`; `agentcode agents --project .` lists them
```

and `run` printed a note first:

```
agentcode: note: this project has its own agent configuration (.agentcode/) that is not trusted, so it is ignored; `agentcode projects trust /home/you/code/proj` shows it and trusts it
```

The project is not trusted, so its files are ignored. Read what they define
with `agentcode projects config`, and if you are content to let them define
programs that run as you, trust it with `agentcode projects trust`
([chapter 10](10-project-trust.md)).

If the project is trusted and the agent is still missing, check:

- `agentcode projects config`: the file may be listed as `not loaded` with
  the reason (bad front matter, an unknown `mcp` name), or the Problems list
  may say the agent names a driver this server does not have.
- `agentcode agents --project .`: plain `agentcode agents` lists only the
  server's own agents, never a project's.
- That you are in the right project. `agentcode projects` lists each
  project's root; a session belongs to the deepest project holding the
  current directory.

`agentcode projects trust` itself can refuse:

```
agentcode: not trusting: there is no terminal to confirm on; read the above and run `agentcode projects trust --yes /home/you/code/proj` to trust without asking
agentcode: this needs the `admin` scope
```

The first comes from a script or pipe: read the preview it printed and run
the command it suggests. The second comes from a network token without the
`admin` scope: run the command on the server's machine, or with a token that
has it.

It also refuses when the files changed after it showed them:

```
agentcode: not trusting: the project's own configuration changed after it was shown; run `agentcode projects trust /home/you/code/proj` again to see it as it is now
```

Something (you, an editor saving, a `git pull`, a running agent) wrote to
`.agentcode/` between the preview and your answer. Nothing was trusted. Run
the command again and read the preview as it is now. In Neovim
(`:AgentCode trust`) and the web UI the same happens: nothing is trusted and
the new state is shown for you to review.

## A project stopped being trusted by itself

`agentcode projects` shows `TRUSTED` `no` for a project you trusted, its
agents are gone, and the session shows a warning such as:

```
This turn changed project `proj`'s own agent configuration (.agentcode/), so the project is no longer trusted and the changed files are not loaded. To use them, review what it loads with `agentcode projects config /home/you/code/proj` and trust it with `agentcode projects trust /home/you/code/proj` (project/trust).
```

The server withdrew trust because the project's own configuration changed
while a turn was running (or a turn was cut off before the server could
check). This is deliberate: an agent that can write `.agentcode/` could
otherwise give itself new commands or rules. It happens even when you made
the edit yourself during the turn, since the server cannot tell who did.
Review what the files define now with `agentcode projects config` and trust
the project again if you are content
([chapter 10](10-project-trust.md#when-the-configuration-changes-while-you-work)).

A warning that the configuration `changed since this session's previous
turn` is different: trust stays, and the changed files are loaded. It tells
you to look at them.

## The server will not start after adding permission rules

```
agentcode: /home/you/.config/agentcode/config.toml: `permissions.rules[0]`: rule 1 ({ action = "execute", effect = "forbid", resource = "rm *" }): unknown effect `forbid` (allow, ask or deny)
```

A rule in your own `[permissions]` table cannot be read, and a mistake in
your `config.toml` stops the server. The message names the rule by its place
(`rules[0]` is the first, `rule 1`) and says what is wrong. A rule takes
exactly `action` (`read`, `edit`, `execute`, `fetch`, `mcp`, `task`),
`resource` (a valid glob) and `effect` (`allow`, `ask`, `deny`)
([chapter 5](05-agents.md#rules-in-configuration-files)). The same mistake
in a project's file does not stop the server: that rule is left out and
listed under `Problems` by `agentcode projects config`.

## The native agent does not follow a rule

- Rules in `config.toml` files and agent files apply only to the native
  agent. Codex, Claude and ACP agents follow their own permission modes and
  configuration.
- A project's rules apply only while the project is trusted.
- Your own rules are read when the server starts; restart it after editing
  them. Any rule is read when a session's agent starts, so a session already
  running keeps the rules it started with.
- The last matching rule decides. A trusted project's `allow` comes after
  your rules, and an agent file's rules after both; only a `deny` of yours
  or of the project's that is the last of those to match cannot be
  overridden ([chapter 5](05-agents.md#the-order-rules-are-checked-in)).
- Writes to `.git`, `.agentcode`, `AGENTS.md` and your configuration ask in
  every mode but `full_access`, whatever an agent file or a project allows
  ([chapter 5](05-agents.md#paths-that-always-ask)).

## A session stopped after its project was untrusted

```
this session runs on agent `helper` from project `proj`'s own configuration (.agentcode/), and the project is no longer trusted, so the session cannot start another turn or reopen; ...
```

The session runs on one of the project's own agents, and someone ran
`agentcode projects untrust`. The turn that was running was allowed to
finish; no further turn starts. Trust the project again to continue the
session, or start a new session on one of your own agents. The transcript is
kept either way.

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

`agentcode doctor` may show such an agent as available but add a note, even when
the file has a `model`:

```
agent tidy     ok      Tidy (native): available, version 0.1.0; no default model: set `model` in the agent settings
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

```
agentcode: server `pinned`: `fingerprint` pins the server's certificate, but its url `ws://devbox:7433` is not wss://, ...
```

A pinned certificate or a `ca_file` needs a `wss://` URL. Change the URL to
`wss://`, or, if the server really has no TLS (a VPN), remove the pin.

```
agentcode: servers file /home/you/.config/agentcode/servers.toml can be read or changed by other users (mode 644); refusing to use it. Make it private with `chmod 600 /home/you/.config/agentcode/servers.toml`
```

The servers file and token files must be yours and private. Run the `chmod`
the message gives ([chapter 7](07-remote.md#private-files)).

```
too many failed pairing attempts; try again later
```

Too many wrong pairing codes came from your address, or from everywhere,
within the last minute. Wait a minute and type the code carefully, or create
a token on the server machine with `agentcode token create` instead.

A client that connects but never completes its handshake is closed after
about ten seconds, and one that sends more than 64 KiB before
authenticating is closed at once ([chapter 7](07-remote.md#before-a-client-authenticates)).
A real client does neither; if one is closed this way, look for a proxy that
delays or alters the connection.

## The server warns about the data directory

```
WARN the data directory /srv/agentcode could be read by other users (mode 755); it is now 700
```

The server found its data directory open to other users and made it private.
Nothing more is needed. If other people or programs relied on reading it,
they no longer can: the database holds every session transcript, so that is
intended. If the server cannot change the mode (the directory belongs to
someone else), it refuses to start:
`cannot make the data directory ... private (mode 700): ...`. Make the
directory yours, or point `data_dir` elsewhere.
