# 3. The command-line program

Everything is one program, `agentcode`. `agentcode --help` lists the
commands and `agentcode <command> --help` describes one.

Output is a table or a sentence by default. With `--json` it is JSON instead,
for scripts. Errors go to standard error, prefixed `agentcode:`, with a
non-zero exit status.

Much of what the commands print comes from elsewhere: agents' messages,
session titles, model names, file names, a project's own files. On a
terminal, control characters and escape sequences in such text are shown as
escapes (`\u001b`, and `\n` inside a table cell) instead of reaching your
terminal, so text cannot clear the screen, retitle the window or forge a
line. When the output is a pipe or a file, the bytes pass through unchanged.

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
| `--token-file FILE` | The file holding the token for `--url`. Default: the `AGENTCODE_TOKEN` environment variable. The file must be yours and readable by you alone (mode 0600), or it is refused ([chapter 7](07-remote.md#private-files)). |
| `--ssh HOST` | Reach a server through `ssh HOST agentcode connect --stdio`. |

`--server` cannot be combined with `--url` or `--ssh`, nor `--url` with
`--ssh`.

## Exit statuses

| Status | Meaning |
|--------|---------|
| 0 | Success. |
| 1 | The command failed (the message says why), or `doctor` found a failing check. |
| 3 | `run`: the agent asked for permission or asked a question, and no flag said how to answer. `projects trust`: there was no terminal to confirm on and no `--yes`. |
| 69 | The server could not be reached, or refused the connection; or the computer a command needs is not connected. |
| 130 | `run`: the turn was interrupted. |

## `agentcode run`: one turn without a user interface

```sh
agentcode run [--agent ID] [--model MODEL] [--project DIR] \
              [--permission allow|deny] [--question decline|first] \
              [--on COMPUTER] [--auto-push] PROMPT...
```

`run` creates a session in the project that holds the current directory (or
`--project DIR`; the directory is added as a project when no project holds
it), sends the prompt, and prints the agent's text as it streams. All words
after the options form the prompt.

`run` picks agents as that project sees them: a trusted project's own agents
are available to `--agent` ([chapter 10](10-project-trust.md)). When the
project has its own configuration that is not trusted, `run` says so on
standard error and goes on with your own agents:

```
agentcode: note: this project has its own agent configuration (.agentcode/) that is not trusted, so it is ignored; `agentcode projects trust /home/you/code/proj` shows it and trusts it
```

An `--agent` the project does not offer is an error:

```
agentcode: no agent `helper`; `agentcode agents --project .` lists them
```

```sh
agentcode run --agent mock "hello there"
```

```
You said: hello there
```

Without `--agent` it takes the first agent that is available. `--model` sets
the session's model (`agentcode --json agents` lists each agent's models).

When the agent asks for something, `run` stops the turn unless a flag says
how to answer, and exits with status 3. It shows everything the request is
about, not only its one-line title: the tool, and every line of the command,
the files or the change it would make:

```
agentcode: the agent asked for permission: Run `rm -rf build`
  | Deletes the build directory.
  What it would do, with tool `bash` (execute):
    command (every line):
      | rm -rf build
Rerun with `--permission allow` or `--permission deny` to answer such requests.
```

A question is shown in full the same way:

```
agentcode: the agent asked:
  Branch:
    | Which branch should I use?
    - main
    - dev
  | Anything else?
Rerun with `--question decline` or `--question first` to answer questions.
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
agentcode agents [--probe] [--project DIR|ID]
```

```
ID      NAME    DRIVER  ORIGIN       STATE      NOTES
codex   Codex   codex   built in     available
claude  Claude  claude  built in     not installed: Claude is not installed: no `claude` program on PATH. Insta…
tidy    Tidy    native  your config  available
```

Lists the agents you can pick, where each comes from, and their state as the
server last checked it. `ORIGIN` is `built in` (offered by agentcode itself),
`your config` (your `config.toml` or agent files) or `project` (a trusted
project's own files). Without `--project` the list is the server's own
agents. `--project` takes a directory inside a project, or a project id, and
lists the agents as that project sees them: a trusted project's agents are
added, and replace any of yours with the same id ([chapter 10](10-project-trust.md)).

The state is `available`, `not installed`, `not signed in`, `failing` (the
check found a problem, for example the program started but never answered),
or
`not checked`, followed by the agent's own message when it is not available.
The server checks its own agents when it starts (a project's agents only
when asked); `--probe` checks them again now, which is
what you want after installing an agent or signing in. An agent of your own
whose command is a relative path is never started for a check: the path
would be resolved in each session's own directory, so the check could run a
different program. It stays `not checked`, with a note saying so; give it
an absolute path to make it checkable. A note says when an
agent file has permission rules that its driver does not enforce
([chapter 5](05-agents.md)).

`agentcode --json agents` shows everything the server knows about each agent:
its probe report, models, options and capabilities.

## `agentcode projects`

```sh
agentcode projects [--all]
agentcode projects config [PATH]
agentcode projects trust [PATH] [--yes]
agentcode projects untrust [PATH]
agentcode projects archive [PATH]
agentcode projects unarchive [PATH]
```

```
ID                                    NAME  GIT  TRUSTED  OWN CONFIG  ROOT
prj_01a23ccbcfe6768384cc5844809ad486  proj  yes  no       yes         /home/you/code/proj
```

Without a subcommand, lists the projects the server knows (`No projects.`
when there are none), in the order the app's sidebar shows them. Archived
projects are left out unless `--all` is given, which marks them
`(archived)`. A project is added the first time a session is started
in it, or by `projects trust`. `GIT` says whether it was a git repository
when it was added. `TRUSTED` says whether the project's own configuration is
loaded, and `OWN CONFIG` whether the project has any: a
`.agentcode/config.toml` or `.agentcode/agents/*.md` at its root.

The subcommands take `PATH`, any directory inside the project (default: the
current directory):

- `config` prints what trusting the project would load: its files, each
  agent with the command line it would run, each MCP server, what each
  replaces, the project's permission rules and each agent's own (those that
  allow without asking first), and a list of problems. It changes nothing. It needs a project
  that already holds `PATH`.
- `trust` prints the same and a one-line summary of the allow rules and of
  the agents that do not ask, asks `Trust this project? [y/N]`, and trusts the
  project on `y`. A directory no project holds is added first. `--yes` (`-y`)
  trusts without asking; without a terminal on standard input and without
  `--yes` it refuses with exit status 3. It trusts exactly what it printed:
  if any of the files changed after the preview was read, the server
  refuses and nothing changes. It needs the `admin` scope.
- `untrust` stops loading the project's own configuration. It needs the
  `admin` scope.
- `archive` takes the project out of what you browse (the app's sidebar,
  this list) together with its sessions. Nothing is deleted. `unarchive`
  brings it back; so does starting a session in it or adding its directory
  again. Each says so when nothing changed.

[Chapter 10](10-project-trust.md) explains the preview line by line, what
trusting changes and what happens to sessions when trust is withdrawn.

`agentcode projects create NAME-OR-URL` makes a project from a name or
clones a repository ([chapter 12](12-computers-and-git.md)).

## `agentcode machines`, `push` and `pr`

```sh
agentcode machines [add HOST [--name NAME] [--command PATH] | remove COMPUTER | connect COMPUTER]
agentcode push SESSION [--message TEXT]
agentcode pr SESSION [--title TEXT] [--body TEXT] [--draft]
```

`machines` lists the other computers this server reaches over SSH, and
adds, removes or retries one. `push` commits what a session changed and
pushes its branch; `pr` pushes, then opens a pull request on GitHub or
shows the one already open. `agentcode run` takes `--on COMPUTER` to run the
session on another computer and `--auto-push` to push after every turn.
When a computer is away, a command that needs it prints
`agentcode: devbox is not connected` and exits with status 69.
[Chapter 12](12-computers-and-git.md) explains all of it.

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
fails. Run inside a project that has its own configuration it is not
trusted with, it adds a `project` warning; inside a trusted project it also
checks the project's agents (which starts their programs).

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

## `agentcode stop`

```sh
agentcode stop [--if-older] [--if-idle]
```

Stops the local server in order, as SIGTERM does: sessions are kept, a turn
that was running is recorded as interrupted, and the next command, editor or
app that needs a server starts one. It waits until the server is gone. With no
server running it says so and starts none. It works on the local server only.

| Option | Meaning |
|--------|---------|
| `--if-older` | Only when the server was built before this program, or does not say when it was built (a server from before servers said). What to run after an update. |
| `--if-idle` | Only when no session has a turn running or a request waiting. |

With `--json` it prints what it found: `state` (`stopped`, `not_running`,
`current`, `unknown` when this program does not know its own build time, or
`busy`), `stopped`, `older`, `busy` (the number of such sessions), and the two
build times when known.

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
`agentcode serve`. See [chapter 1](01-install.md). `install` refuses when the
program's path or your `PATH` holds a line break or another control
character, which would add lines of their own to the service file.
