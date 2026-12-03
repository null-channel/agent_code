# 3. The command-line program

Everything is one program, `agentcode`. `agentcode --help` lists the
commands and `agentcode <command> --help` describes one.

Output is a table or a sentence by default. With `--json` it is JSON instead,
for scripts. Errors go to standard error, prefixed `agentcode:`, with a
non-zero exit status.

Except for `serve`, `service` and `models`, every command talks to a server.
Unless told otherwise it uses the local server and starts one in the
background when none is running ([chapter 1](01-install.md)).

## Options every command takes

| Option | Meaning |
|--------|---------|
| `--json` | Print JSON instead of tables and sentences. |
| `--socket PATH` | The local server's socket. Default: `$AGENTCODE_SOCKET`, else `$XDG_RUNTIME_DIR/agentcode/agentcode.sock`. |
| `--no-start` | Do not start a local server when none is running; fail instead. |
| `--server NAME` | Use the server named `NAME` in `servers.toml` ([chapter 7](07-remote.md)). |
| `--url URL` | Reach a server by WebSocket (`ws://` or `wss://`). |
| `--token-file FILE` | The file holding the token for `--url`. Default: the `AGENTCODE_TOKEN` environment variable. |
| `--ssh HOST` | Reach a server through `ssh HOST agentcode connect --stdio`. |

`--server` cannot be combined with `--url` or `--ssh`, nor `--url` with
`--ssh`.

## Exit statuses

| Status | Meaning |
|--------|---------|
| 0 | Success. |
| 1 | The command failed (the message says why), or `doctor` found a failing check. |
| 3 | `run`: the agent asked for permission or asked a question, and no flag said how to answer. |
| 69 | The server could not be reached, or refused the connection. |
| 130 | `run`: the turn was interrupted. |

## `agentcode run`: one turn without a user interface

```sh
agentcode run [--agent ID] [--model MODEL] [--project DIR] \
              [--permission allow|deny] [--question decline|first] PROMPT...
```

`run` creates a session in the project that holds the current directory (or
`--project DIR`; the directory is added as a project when no project holds
it), sends the prompt, and prints the agent's text as it streams. All words
after the options form the prompt.

```sh
agentcode run --agent mock "hello there"
```

```
You said: hello there
```

Without `--agent` it takes the first agent that is available. `--model` sets
the session's model (`agentcode --json agents` lists each agent's models).

When the agent asks for something, `run` stops the turn unless a flag says
how to answer, and exits with status 3:

```
agentcode: the agent asked for permission: Run `rm -rf build`. Rerun with `--permission allow` or `--permission deny` to answer such requests.
```

`--permission allow` allows each request once; `--permission deny` denies.
`--question first` picks the first option of every question and
`--question decline` declines to answer.

Ctrl-C interrupts the turn on the server (so the agent does not keep working
after `run` is gone) and waits for it to end; a second Ctrl-C stops waiting.

```
agentcode: interrupting the turn (Ctrl-C again to stop waiting)

agentcode: the turn was interrupted
```

With `--json`, `run` prints every event of the session as one JSON object
per line instead of the text, for example:

```json
{"scope":"session","session_id":"ses_01a2…","seq":1,"ts":"2026-12-03T10:45:03.703Z","type":"turn.started","data":{"turn":{…}}}
```

The session stays on the server; `agentcode sessions` lists it and the
Neovim plugin can open it.

## `agentcode sessions`

```sh
agentcode sessions [--all] [--project ID] [--limit N]
```

```
ID                                    AGENT  STATUS  UPDATED                   TITLE
ses_01a23b81dc157508b03dcccad1dcb8b0  mock   idle    2026-12-03T10:44:55.978Z  -
```

Lists sessions, the most recently updated first. `--all` includes archived sessions (their status
says `(archived)`), `--project` takes a project id from `agentcode projects`,
and `--limit` caps the count. With no sessions it prints `No sessions.`

## `agentcode agents`

```sh
agentcode agents [--probe]
```

```
ID      NAME    DRIVER  STATE      NOTES
codex   Codex   codex   available
claude  Claude  claude  not installed: Claude is not installed: no `claude` program on PATH. Insta…
tidy    Tidy    native  available
```

Lists the agents you can pick and their state as the server last checked it:
`available`, `not installed`, `not signed in`, `error`, or `not checked`,
followed by the agent's own message when it is not available. The server
checks every agent when it starts; `--probe` checks them again now, which is
what you want after installing an agent or signing in. A note says when an
agent file has permission rules that its driver does not enforce
([chapter 5](05-agents.md)).

`agentcode --json agents` shows everything the server knows about each agent:
its probe report, models, options and capabilities.

## `agentcode projects`

```
ID                                    NAME   GIT  ROOT
prj_01a23b81dc1270c5b00a3643b3159a14  proj   yes  /home/you/code/proj
```

Lists the projects the server knows. A project is added the first time a
session is started in it. `GIT` says whether it was a git repository when it
was added.

## `agentcode usage`

```sh
agentcode usage [--since WHEN] [--until WHEN] [--by day|agent|model|project|session]
agentcode usage [--since WHEN] [--until WHEN] export [--format csv|json] [-o FILE]
```

Totals per day (or per agent, model, project or session), then the overall
total and notes on the wording:

```
Day         Turns   In  Out  Cache read    Cost  Billing  Working  Waiting  Tool calls  Files  Lines
2026-12-03      8  600  150         300  $0.006  —             1s      <1s           3      0  +0 -0
----------------------------------------------------------------------------------------------------
Total           8  600  150         300  $0.006  —             1s      <1s           3      0  +0 -0

Files changed counts a file once for each turn that touched it.
—: not reported.
```

`WHEN` is an age (`30m`, `24h`, `7d`, `2w`, or seconds as `90s`), a date
(`2026-11-01`, midnight UTC) or an RFC 3339 time. Without `--since` every
recorded turn counts. With nothing in the period it prints
`No usage in this period.`

`export` writes one row per turn, as CSV (the default) or a JSON array, to
standard output or to `-o FILE` (created with mode 0600). The period options
go before `export`:

```sh
agentcode usage --since 7d export --format json -o usage.json
```

```
Wrote 13 rows to usage.json.
```

[Chapter 8](08-usage-and-telemetry.md) explains every column.

## `agentcode telemetry`

```sh
agentcode telemetry status | enable | disable | preview | log | reset-id
```

```
Telemetry    off
Why          off by default
Endpoint     none
Last report  never
```

`status` says whether telemetry is on and why, where reports would go, and
when the last one was sent. `enable` and `disable` change the setting and
print the new status. `preview` prints exactly the JSON the next report would
contain, `log` every report this server has sent (`No reports have been sent
from this server.` when none), and `reset-id` replaces the random install id.
[Chapter 8](08-usage-and-telemetry.md) has the details.

## `agentcode setup`

```sh
agentcode setup [--telemetry yes|no]
```

Asks once whether to turn telemetry on, with No as the default answer. The
answer is recorded on the server and the question is not asked again:

```
Setup is done. Telemetry was already decided and is off; `agentcode telemetry enable` or `disable` changes it.
```

Without a terminal and without `--telemetry` it asks nothing and changes
nothing.

## `agentcode token` and `agentcode pair`

```sh
agentcode token create NAME [--scope read|operate|admin]... [--expires-in 30d] [--save FILE]
agentcode token list
agentcode token revoke ID
agentcode pair [--scope SCOPE]... [--name NAME] [--ttl SECS]
```

Tokens let clients connect over the network. Creating one prints its secret
once:

```
Created token tok_01a23b8266e8759d9beb865b8fcc050b (laptop) with scopes read,operate.
Its secret is shown only now; store it somewhere safe:
act_f6e5…
```

`pair` prints a one-time code that a client exchanges for a token:

```
Pairing code: F927-CVVF
It works once and expires at 2026-12-03T10:55:31.518Z.
```

These need the `admin` scope, which the local socket always has.
[Chapter 7](07-remote.md) covers scopes, expiry and pairing.

## `agentcode models refresh`

```sh
agentcode models refresh URL
```

Downloads a model catalog (context sizes and list prices, used for cost
estimates) from a URL you name, checks it, and saves it as `models.json` in
the data directory:

```
Downloaded a catalog of 19 models to /home/you/.local/share/agentcode/models.json. A running server uses it after it restarts.
```

Nothing fetches a catalog on its own; without this file the server uses the
catalog built into the program. The URL must start with `https://` or
`http://`; the file is replaced only when the download is a valid catalog.

## `agentcode doctor`

Checks the install; see [chapter 1](01-install.md). Exits 1 when a check
fails.

## `agentcode serve`

```sh
agentcode serve [--listen ADDR] [--tls-cert FILE --tls-key FILE] [--allow-plaintext]
                [--allow-origin ORIGIN]... [--web DIR] [--mock] [--no-probe]
```

Runs the server in the foreground until SIGINT or SIGTERM. Logs go to
standard error.

| Option | Meaning |
|--------|---------|
| `--listen ADDR` | Also accept WebSocket connections on this address, for example `127.0.0.1:7433`. |
| `--tls-cert FILE`, `--tls-key FILE` | Serve the WebSocket listener over TLS with this PEM certificate and key. Both or neither. |
| `--allow-plaintext` | Allow a plaintext listener on an address other than loopback (for a VPN). |
| `--allow-origin ORIGIN` | Allow browser pages from this origin to connect (repeatable). |
| `--web DIR` | Serve the files in `DIR` (a built web UI) on the WebSocket listener. |
| `--mock` | Register the scripted `mock` agent (same as `AGENTCODE_MOCK_DRIVER=1`). |
| `--no-probe` | Do not check every agent at start. |

[Chapter 7](07-remote.md) explains the network options.

## `agentcode connect --stdio`

The bridge an editor runs. It speaks line-delimited JSON-RPC on standard input
and output and forwards it to a server: the local one (started when needed),
or the one `--server`, `--url` or `--ssh` names. You do not run it yourself;
the Neovim plugin does. [Chapter 7](07-remote.md) describes what it does when
the connection drops.

## `agentcode service`

```sh
agentcode service install [--print] | start | stop | status | uninstall
```

Manages a systemd user unit on Linux, or a launchd agent on macOS, that runs
`agentcode serve`. See [chapter 1](01-install.md).
