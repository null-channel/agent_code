# 4. Configuration

agentcode works without any configuration: the Codex and Claude agents need
none. You write a configuration file to add agents, connect an ACP agent,
configure model providers for the native agent, or change where things live.

## The files

| File | What it holds |
|------|---------------|
| `~/.config/agentcode/config.toml` | The server's configuration (this chapter). |
| `~/.config/agentcode/agents/*.md` | Agent files ([chapter 5](05-agents.md)). |
| `~/.config/agentcode/servers.toml` | Named remote servers, for clients ([chapter 7](07-remote.md)). It must be readable by you alone (mode 0600). |
| `<project>/.agentcode/config.toml` | A project's own agents, MCP servers and permission rules. Read only for a project you trust ([chapter 10](10-project-trust.md)). |
| `<project>/.agentcode/agents/*.md` | A project's own agent files. Read only for a project you trust. |

`~/.config` is `$XDG_CONFIG_HOME` when that is set to an absolute path.

The server reads your `config.toml` and agent files once, when it starts.
After editing them, restart the server ([chapter 1](01-install.md)). Every
file is optional; a missing file is the same as an empty one.

A project's own files are never merged into your configuration. They are
ignored until you trust the project with `agentcode projects trust`. For a
trusted project the server reads them again whenever it works out that
project's agents, so changes there apply without a restart, and only to
sessions in that project. They may set `[agents.<id>]`, `[mcp.<name>]` and
`[permissions]` tables and nothing else; a `[server]`, `[providers]`,
`[drivers]` or any other table in them is ignored and reported. A mistake in
a project's file never stops the server: the file (or the one table, agent
or rule) is skipped and `agentcode projects config` says why.
[Chapter 10](10-project-trust.md) covers all of this.

A mistake in your own `config.toml` stops the server from starting, with a
message naming the file and the key:

```
agentcode: /home/you/.config/agentcode/config.toml: unknown key `server.nmae`
agentcode: /home/you/.config/agentcode/config.toml: `server.usage_time_zone`: `Europe/Prague` is not `local`, `utc` or an offset like `+02:00`
```

When the server was being started in the background by a command, that
command shows the same message, taken from the server's log.

Unknown keys are errors in `[server]`, `[server.limits]`, `[usage]`,
`[projects]`, `[permissions]` and the `[mcp.*]` tables. Top-level tables agentcode does not use are ignored without
a warning, so check the spelling of table names (`[providers]`, not
`[provider]`).

## A complete example

```toml
[server]
name = "workstation"

[agents.reviewer]
driver = "acp"
name = "Reviewer"
command = ["my-review-agent", "--acp"]

[providers.anthropic]
kind = "anthropic"
api_key = { env = "ANTHROPIC_API_KEY" }

[drivers.native]
model = "anthropic/claude-opus-5-5"
```

## `[server]`

| Key | Default | Meaning |
|-----|---------|---------|
| `name` | the computer's host name | The server's display name, shown to clients; where a session runs is named by it. |
| `data_dir` | `~/.local/share/agentcode` | Where the database, logs and worktrees live. Must be an absolute path. |
| `usage_time_zone` | `"local"` | Which time zone `agentcode usage` groups days in: `"local"` (the machine's offset when the server starts), `"utc"`, or a fixed offset such as `"+02:00"`. |
| `telemetry_endpoint` | the build's default | Where telemetry reports are sent, if telemetry is on. `""` means nowhere. Must be `https`, or `http` to a loopback address. See [chapter 8](08-usage-and-telemetry.md). |

## `[server.limits]`

Every key is optional and takes a positive whole number. You should not need
these; they exist for unusual setups.

| Key | Default | Meaning |
|-----|---------|---------|
| `idle_timeout_secs` | 300 | How long a session with no turn, no open request and no client attached stays loaded before the server closes its agent session. It is reopened when needed. Sessions of agents that cannot resume are kept open. |
| `driver_call_timeout_secs` | 120 | The longest one call to an agent's driver may take before the session is treated as broken. |
| `probe_timeout_secs` | 30 | The longest an agent check may take; a slower one reports the agent as not installed, saying it timed out. |
| `maintenance_interval_secs` | 600 | How often old events, expired tokens and pairing codes are cleaned up. |
| `event_retention_days` | 30 | Events older than this may be pruned (a session's result is kept). |
| `event_keep_latest` | 2000 | The newest events of each session are kept whatever their age. |
| `outbound_queue` | 1024 | Messages queued for one client before it is told it fell behind. |
| `inbound_queue` | 64 | Messages accepted from one client before it is made to wait. |
| `driver_event_buffer` | 256 | Events buffered from one agent session. |
| `actor_queue` | 256 | Commands queued for one session before callers are told it is busy. |
| `tool_content_bytes` | 262144 | Longer tool output (terminal output, diffs) is shortened when stored, keeping its start and end. |
| `item_text_bytes` | 4194304 | Longer message and reasoning text is shortened when stored. |
| `result_bytes` | 8388608 | The largest file read or diff returned to a client; the rest is marked as cut. |
| `pairing_attempts` | 5 | Wrong pairing codes one connection may try before it is closed. |

## `[usage]`

| Key | Default | Meaning |
|-----|---------|---------|
| `keep_after_delete` | `false` | Keep a session's usage rows when the session is deleted, so totals do not shrink. |

The value is stored in the database when the server starts with the key set.
Removing the key later keeps the stored value; set it to `false` to turn it
off again.

## `[projects]`

Where new projects go, and how the server works with their git
repositories ([chapter 12](12-computers-and-git.md)).

| Key | Default | Meaning |
|-----|---------|---------|
| `dir` | `"~/code"` | Where a new project or a clone is put, when no directory is given. Absolute, or beginning with `~/`. |
| `gh` | `"gh"` | The GitHub CLI: a name looked up on `PATH`, or a path. The server runs it to create a GitHub repository and to open a pull request, and never reads its token or configuration. Where it is not found, those two are not offered. |
| `fetch` | `true` | Before each new session, fetch `origin` (10 seconds at most) and fast-forward a checkout that has no changes of its own and is only behind. `false` turns this off. |

Git runs with your own git configuration, credentials, SSH settings and
hooks, and never asks a question: anything that would need a password or a
host-key answer fails with git's message. A clone is given 15 minutes, a
push 2 minutes.

## `[agents.<id>]`

One table per agent you define. The table name is the agent's id, which you
use in `--agent`, `:AgentCode new <id>` and so on. Defining an id that already
exists (`[agents.codex]`) replaces that agent entirely; set `name` too if you
want to keep its display name.

| Key | Meaning |
|-----|---------|
| `driver` | Required. Which driver runs the agent: `codex`, `claude`, `acp`, `native` or `ext` ([chapter 5](05-agents.md), [chapter 6](06-drivers.md)). |
| `name` | Display name. Default: the id. |
| `description` | One sentence about the agent. |
| `model` | The model new sessions start with. |
| `effort` | The reasoning effort new sessions start with. |
| `permission_mode` | The permission mode new sessions start with: `ask`, `accept_edits`, `plan`, `auto` or `full_access`. |
| `mcp` | A list of names from `[mcp]`: the MCP servers this agent gets. |

The same table in a trusted project's `.agentcode/config.toml` defines an
agent for that project only; an id you already use is replaced in that
project ([chapter 10](10-project-trust.md)).

Every other key is passed to the driver as the agent's settings. Each driver's
settings are listed in [chapter 5](05-agents.md); for example `command` for an
ACP agent:

```toml
[agents.my-acp-agent]
driver = "acp"
command = ["my-agent", "--acp"]
```

## `[mcp.<name>]`

MCP servers, by name, for agents to use. An agent gets only the servers its
`mcp` list names. The Codex, Claude, ACP and native drivers all accept MCP
server definitions.

```toml
[mcp.tickets]
command = ["my-ticket-server", "--stdio"]
env = { TICKETS_LOG = "warn" }

[mcp.docs]
type = "http"
url = "https://mcp.example.com/mcp"

[agents.reviewer]
driver = "claude"
mcp = ["tickets", "docs"]
```

| Key | Meaning |
|-----|---------|
| `type` | `stdio`, `http` or `sse`. May be left out when `command` is set (then `stdio`). |
| `command` | For `stdio`: the program and its arguments. |
| `env` | For `stdio`: extra environment variables. |
| `cwd` | For `stdio`: the working directory. |
| `url` | For `http` and `sse`: the server's URL. |
| `headers` | For `http` and `sse`: extra HTTP headers. |

A trusted project's `.agentcode/config.toml` may define `[mcp.<name>]`
tables too. They reach only sessions in that project, and a project server
with the same name as one of yours replaces yours there
([chapter 10](10-project-trust.md)).

## `[permissions]`

Permission rules for the native agent: what it may do without asking, what
it must ask about, and what it is refused.

```toml
[permissions]
rules = [
  { action = "execute", resource = "git diff*", effect = "allow" },
  { action = "execute", resource = "git push*", effect = "deny" },
  { action = "fetch",   resource = "https://docs.rs/*", effect = "allow" },
]
```

| Key | Meaning |
|-----|---------|
| `rules` | A list of rules, each `{ action, resource, effect }` and nothing else. `action` is `read`, `edit`, `execute`, `fetch`, `mcp` or `task`; `resource` a pattern; `effect` `allow`, `ask` or `deny`. |

Your rules apply to every native session, in every project. A `deny` among
them cannot be overridden by an agent file. A malformed rule stops the server
from starting, naming the rule. A trusted project's `.agentcode/config.toml`
may carry the same table; its rules apply to that project's sessions and are
checked after yours. Codex, Claude and ACP agents are not given these rules.
[Chapter 5](05-agents.md#permission-rules) explains how rules are matched and
in which order, with a complete example of this file and of a project's.

## `[providers.<name>]`

Model providers for the native agent. See [chapter 5](05-agents.md) for the
details and examples.

| Key | Meaning |
|-----|---------|
| `kind` | `anthropic` (Messages API), `openai` (Responses API) or `openai_compatible` (Chat Completions: Ollama, llama.cpp, vLLM, OpenRouter and similar). |
| `base_url` | The API's address. Required for `openai_compatible`; the others have their vendor's default. |
| `api_key` | Where the key comes from: `{ env = "VARIABLE" }` or `{ file = "/path/to/key" }`. The file must not be readable by group or others (mode 0600). Leave out for servers that need no key. |
| `headers` | Extra headers sent with every request. |
| `options` | A table of provider options, below. |

`[providers.<name>.options]`, all optional:

| Key | For | Default | Meaning |
|-----|-----|---------|---------|
| `connect_timeout_secs` | all | 30 | Connection timeout in seconds. |
| `refusal_fallback` | `anthropic` | `true` | Send the API's refusal fallback for the models it applies to. |
| `thinking_display` | `anthropic` | `"summarized"` | `"summarized"` or `"omitted"`. |
| `eager_input_streaming` | `anthropic` | `true` | Turn off for proxies that reject the field. |
| `reasoning_summary` | `openai` | `"auto"` | `"auto"`, `"concise"` or `"detailed"`. |
| `store` | `openai` | `false` | Ask the provider to store responses. |
| `stream_usage` | `openai_compatible` | `true` | Ask for a usage report at the end of each streamed answer. |

A provider that cannot be set up (a key that is not set, an unknown key in
its table) does not stop the server. It logs a warning, and the native agent
has no providers:

```
WARN [providers]: configuration error: provider anthropic: configuration error: environment variable ANTHROPIC_API_KEY is not set or is empty
```

Keys are read when the server starts.

## `[drivers.native]`

| Key | Meaning |
|-----|---------|
| `model` | A model id, `provider/model`, for example `"anthropic/claude-opus-5-5"`. With this set and the provider configured, the server offers a built-in agent with the id `native`. Without it there is no `native` agent, but agent files can still use the native driver. |

## `[drivers.claude]`

| Key | Default | Meaning |
|-----|---------|---------|
| `node` | `node` on `PATH` | The Node program the Claude driver runs under. |
| `bridge` | found automatically | The Claude driver's `main.mjs`. A leading `~/` is expanded. |

Without `bridge`, the driver is looked for in this order: the
`AGENTCODE_CLAUDE_BRIDGE` environment variable; `../lib/agentcode/driver-claude/main.mjs`
and `driver-claude/main.mjs` next to the `agentcode` program;
`drivers/claude/dist/main.mjs` in a directory above the program; and the same
path in the checkout the program was built from. `agentcode doctor` shows
which one it found.

## Environment variables

| Variable | Read by | Meaning |
|----------|---------|---------|
| `XDG_CONFIG_HOME` | all | Base of the config directory (default `~/.config`). |
| `XDG_DATA_HOME` | server | Base of the data directory (default `~/.local/share`). |
| `XDG_RUNTIME_DIR` | all | Base of the socket directory. |
| `AGENTCODE_SOCKET` | all | The socket path, overriding the default. `--socket` overrides this. |
| `AGENTCODE_TOKEN` | clients | The token for `--url` when `--token-file` is not given. |
| `AGENTCODE_CLAUDE_BRIDGE` | server, `doctor` | The Claude driver's `main.mjs`, when `[drivers.claude] bridge` is not set. |
| `AGENTCODE_MOCK_DRIVER` | server | `1`, `true` or `yes` registers the scripted `mock` agent. |
| `AGENTCODE_LOG` | all | The log filter: `info`, `debug`, `warn`, or per module such as `ac_server=debug`. The server logs at `info` by default, other commands at `warn`. |
| `DO_NOT_TRACK` | server | Any value other than empty, `0` or `false` forces telemetry off. |
| `AGENTCODE_TELEMETRY` | server | `off`, `0`, `false` or `no` forces telemetry off. |

## Where things live

| What | Where |
|------|-------|
| Configuration | `~/.config/agentcode/` (`$XDG_CONFIG_HOME/agentcode`) |
| Data | `~/.local/share/agentcode/` (`$XDG_DATA_HOME/agentcode`), or `[server] data_dir` |
| Which projects are trusted | in the database |
| The database: sessions, events, usage, tokens, settings | `<data>/agentcode.db` |
| The log of a server started in the background | `<data>/server.log` |
| A downloaded model catalog | `<data>/models.json` |
| The native agent's session histories and saved "always allow" rules | `<data>/native/` |
| Session worktrees | `<data>/worktrees/` |
| The socket | `$XDG_RUNTIME_DIR/agentcode/agentcode.sock`; without `XDG_RUNTIME_DIR`, `<temp dir>/agentcode-<uid>/agentcode.sock` |
| The running server's process id | `agentcode.sock.pid`, next to the socket |

The data directory is private to you. The server creates it with mode 0700,
and when it finds an existing one that others can read (for example a
`data_dir` an administrator created with mode 0755), it makes it 0700 and
logs a warning:

```
WARN the data directory /srv/agentcode could be read by other users (mode 755); it is now 700
```

The database and the files SQLite keeps beside it (`agentcode.db-wal`,
`agentcode.db-shm`), the server log and the pid file are mode 0600. The
socket is mode 0600, and its directory must belong to you and must not be
writable by anyone else, or the server refuses to use it
([chapter 9](09-troubleshooting.md)).
Checkpoints are stored in your project's own git repository, under hidden
refs (`refs/agentcode/checkpoints/`) that no branch, tag or log shows.
