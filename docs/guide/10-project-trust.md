# 10. A project's own configuration, and trusting it

A repository can carry agentcode configuration of its own: agents that suit
that code base, and the MCP servers they use. Because those files can name
programs that the server will run as you, the server ignores them until you
look at what they define and say that you trust the project. This chapter
explains what a project may define, how to read the preview before trusting
it, how to trust and stop trusting it, and what changes when you do.

Everything here is done with the command-line program. The Neovim plugin
and the web UI do not have their own trust commands yet; use
`agentcode projects trust` from a terminal on the server's machine.

## What a project can carry

The files live in a directory `.agentcode/` at the project's root (the
directory the server knows as the project, as `agentcode projects` lists it):

| File | What it may define |
|------|--------------------|
| `.agentcode/config.toml` | `[agents.<id>]` tables and `[mcp.<name>]` tables, written exactly as in your own `config.toml` ([chapter 4](04-configuration.md)). |
| `.agentcode/agents/*.md` | Agent files, written exactly as your own ([chapter 5](05-agents.md#agent-files)). The file name without `.md` is the agent's id. |

Nothing else. A project's `config.toml` cannot set `[server]`, `[providers]`,
`[drivers]`, `[usage]`, limits or anything else: such a table is ignored and
shown as a problem in the preview. So a project can never change where the
server keeps its data, what it listens on, which model providers it uses or
which keys it reads.

What a project's agents and MCP servers can do is still a lot:

- An agent can use any driver: an ACP agent or your own driver runs the
  `command` the file names; a Codex or Claude agent can name another
  program with `command` or `path`; a native agent brings its own
  instructions and permission rules.
- An agent with the same id as one of yours, or a built-in one, **replaces**
  it in that project. A file `.agentcode/agents/claude.md` makes `claude`
  mean the project's definition whenever you work in that project.
- An MCP server runs the command it names (or connects to its URL). A project
  server with the same name as one in your own configuration replaces yours
  for every agent working in that project.

Some limits on what is read: the server reads files only from inside the
project root (a `.agentcode` directory, an `agents` directory or a file that
is a symbolic link leading outside the project is refused), at most 64 agent
files (the first by name), and no file larger than 128 KiB. Agent files
whose names start with `.` are skipped.

The project's `AGENTS.md` is a separate matter: the native agent reads it
into its instructions in every project, trusted or not, because it is text
for the model, not a definition of programs to run. Likewise, the agent
programs themselves (Codex, Claude Code) read their own project settings by
their own rules; trust in agentcode covers only `.agentcode/`.

## Until you trust it, it is ignored

Every project starts untrusted. Its `.agentcode/` files are not loaded, its
agents do not exist for the server, and nothing in them runs. The
command-line program tells you when it notices such files:

`agentcode projects` shows it in the `OWN CONFIG` column:

```
ID                                    NAME  GIT  TRUSTED  OWN CONFIG  ROOT
prj_01a23ccbcfe6768384cc5844809ad486  proj  yes  no       yes         /home/you/code/proj
```

`agentcode run` prints a note on standard error and carries on with your own
agents:

```
agentcode: note: this project has its own agent configuration (.agentcode/) that is not trusted, so it is ignored; `agentcode projects trust /home/you/code/proj` shows it and trusts it
```

`agentcode doctor`, run inside the project, adds a warning line:

```
project        warn    /home/you/code/proj has its own agent configuration (.agentcode/) that is not trusted, so it is ignored; `agentcode projects config` shows it and `agentcode projects trust` trusts it
```

Asking for one of the project's agents fails. `agentcode run --agent helper`
says:

```
agentcode: no agent `helper`; `agentcode agents --project .` lists them
```

and a client that asks the server directly to start a session on such an
agent gets an error that says why:

```
agent `helper` is defined by project `proj`'s own configuration (.agentcode/), which is not loaded because the project is not trusted; review what it loads with `agentcode projects config /home/you/code/proj` and trust it with `agentcode projects trust /home/you/code/proj` (project/trust)
```

## Seeing what trusting would load

```sh
agentcode projects config [PATH]
```

`PATH` is any directory inside the project; the default is the current
directory. The server reads and parses the files and does nothing else: it
runs no command, starts no agent or MCP server and changes nothing. If no
project holds the directory yet, `config` says so and suggests
`agentcode projects trust`, which adds it.

The examples in this chapter come from a test project whose agents use the
scripted `mock` driver ([chapter 1](01-install.md#trying-it-without-a-real-agent))
and an ACP agent. For a project with three agent files (one of them broken),
an `[agents.lint]` table, an MCP server and a `[server]` table it may not
set:

```
Project proj (/home/you/code/proj)
Trusted: no: its own configuration is ignored

Files:
  .agentcode/config.toml
  .agentcode/agents/broken.md  (not loaded: invalid front matter: did not find expected ',' or ']' at line 2 column 1, while parsing a flow sequence at line 1 column 7)
  .agentcode/agents/helper.md
  .agentcode/agents/mock.md

Agents:
  lint  (.agentcode/config.toml)
    driver: acp
    runs: ./scripts/lint-agent --acp
    sets environment variables: LINT_LEVEL
  helper  (.agentcode/agents/helper.md)
    driver: mock
    name: Helper
    description: Helps.
    runs: the driver's own program
  mock  (.agentcode/agents/mock.md)
    driver: the driver of the agent it replaces
    name: Mock (project)
    runs: the driver's own program
    replaces the built-in agent `mock` in this project

MCP servers:
  tools  (stdio, .agentcode/config.toml)
    runs: tool-server --stdio
    sets environment variables: TOOL_TOKEN

Problems:
  .agentcode/config.toml `server`: a project's configuration may only set [agents] and [mcp]; `server` is ignored
  .agentcode/config.toml `agents.lint`: agent `lint` also sets driver settings not shown here: `startup_timeout_secs`; they are passed to its driver as written and can change which program runs and how, so read .agentcode/config.toml before trusting
```

How to read it:

- **Files** lists every file that would be loaded. A file marked
  `not loaded` has an error; it defines nothing, and trusting does not load
  it.
- **Agents** lists each agent with the file that defines it. `runs:` is the
  command line the server would start for it, program first, when the
  definition names one. `the driver's own program` means it names none and
  the driver starts its usual program (`codex`, Claude Code, the native
  loop). `replaces` says when the agent takes the place of one of yours
  (`your own agent (your configuration)`) or a built-in one, in this
  project. The model, permission mode and whether the file carries
  permission rules are shown when set.
- **MCP servers** lists each server with the command it runs (`runs:`) and
  its working directory (`in:`), or the URL it connects to
  (`connects to:`), and whether it replaces one of your own.
- Environment variables and HTTP headers are shown **by name only**. Their
  values never appear in the preview, so it is safe to paste, but it also
  means you have to open the file to see them.
- **Problems** lists what is ignored or not shown. Read it every time. Most
  importantly, for each agent it names **every driver setting the preview
  does not display**. Settings such as `path` and `setting_sources`
  (Claude), `args` and `codex_home` (Codex) are passed to the driver
  as written and can change which program runs and with which
  configuration. The preview cannot judge them; the problem line tells you
  which file to open and read before you trust the project. An agent naming
  a driver this server does not have is listed here too.

Every value that comes from the project's files is printed on one line with
control characters shown as escapes (`\n`, `\u001b`), so a file cannot fake
lines of this listing or write to your terminal.

`agentcode --json projects config` prints the project and the preview as
JSON, with the same fields.

## Trusting a project

```sh
agentcode projects trust [PATH] [--yes]
```

`trust` shows the same preview, then asks, with No as the default:

```
Trusting this project lets the files above define agents, the commands the server runs for them, their permission rules and MCP servers, for this project. Trust stays until you run `agentcode projects untrust`.

Trust this project? [y/N]
```

`y` or `yes` trusts it:

```
Trusted. The server now loads this project's own configuration.
```

Anything else, including an empty line, leaves it untrusted:

```
Not trusted. The project's own configuration stays ignored.
```

Details:

- `PATH` defaults to the current directory. A directory no project holds is
  added as a project first.
- After you answer yes, `trust` reads the preview again. If the files
  changed while the question waited, it refuses instead of trusting
  something you did not see:

  ```
  agentcode: not trusting: the project's own configuration changed after it was shown; run `agentcode projects trust /home/you/code/proj` again to see it as it is now
  ```

- Without a terminal on standard input (a script, a pipe), `trust` prints
  the preview, refuses and exits with status 3. The message names the
  project's root, so the command it suggests trusts exactly the project you
  were shown:

  ```
  agentcode: not trusting: there is no terminal to confirm on; read the above and run `agentcode projects trust --yes /home/you/code/proj` to trust without asking
  ```

- `--yes` (`-y`) trusts without asking. It still prints the preview. With
  `--json`, `trust` asks nothing, so it needs `--yes`.
- A project that is already trusted stays so: `The project is already
  trusted.`
- Trusting needs the `admin` scope. The local socket always has it; a
  network token without it is refused ([chapter 7](07-remote.md#tokens-and-scopes)):

  ```
  agentcode: this needs the `admin` scope
  ```

  Reading the preview needs only `read`.
- `PATH` is resolved on the machine where you run the command. With
  `--server`, `--url` or `--ssh` the same path must name the project on the
  server's machine; it is simplest to run `trust` on the server's machine.

Trust belongs to the project, not to the files as they were when you
looked. The server reads a trusted project's files again whenever it works
out that project's agents, so later changes (your edits, a `git pull`, a
branch switch) take effect without a restart and without another question.
Trusting a project that has no `.agentcode/` yet also means that files added
later are loaded unseen. Run `agentcode projects config` again after pulling
changes to `.agentcode/` from someone else.

## What changes once a project is trusted

Its agents appear **for that project only**. `agentcode agents` alone shows
the server's agents; `--project` shows them as one project sees them, with
an `ORIGIN` column saying where each comes from:

```sh
agentcode agents --project .
```

```
ID      NAME            DRIVER  ORIGIN    STATE        NOTES
codex   Codex           codex   built in  available
claude  Claude          claude  built in  available
mock    Mock (project)  mock    project   not checked
lint    lint            acp     project   not checked
helper  Helper          mock    project   not checked
```

`ORIGIN` is `built in` (an agent agentcode offers by itself), `your config`
(from your `config.toml` or `~/.config/agentcode/agents/`) or `project`.
`--project` takes a directory inside the project or a project id. The server
checks its own agents when it starts, but a project's agents only when asked:
they show `not checked` until you add `--probe` (or run `agentcode doctor`
in the project). Checking an agent starts its program, so this happens only
once the project is trusted.

In that project:

- `agentcode run --agent helper ...` and any client starting a session there
  can use the project's agents.
- An agent the project redefines (`mock` above) is the project's version
  for sessions started in that project. Other projects still see yours.
- MCP servers the project defines are given to the project's agents that
  name them, and replace your own servers of the same name for every agent
  working in that project.
- A native agent never writes into the project's `.agentcode/` directory
  without asking you, in any mode except `full_access` (plan mode refuses it
  like any other write). This holds in every project; it matters most in a
  trusted one, where the files are loaded again as they change and an agent
  could otherwise rewrite the rules it runs under.

## Stopping trusting a project

```sh
agentcode projects untrust [PATH]
```

```
No longer trusted. The project's own configuration is ignored; sessions on its agents finish a running turn and then stop.
```

For a project that was not trusted it says `The project was not trusted;
nothing changed.` Like `trust`, it needs the `admin` scope.

What happens to existing sessions:

- **A session started on one of the project's agents** finishes the turn it
  is running, if any. After that it cannot start another turn or be
  reopened. Trying says why:

  ```
  this session runs on agent `helper` from project `proj`'s own configuration (.agentcode/), and the project is no longer trusted, so the session cannot start another turn or reopen; review what it loads with `agentcode projects config /home/you/code/proj` and trust it with `agentcode projects trust /home/you/code/proj` (project/trust)
  ```

  Its transcript stays; trusting the project again lets it continue.
- **A session on one of your own or a built-in agent** that was using
  something from the project (one of its MCP servers, or for a native agent
  the project's subagent definitions) is reopened on your
  agent as you configured it, before its next turn, so nothing from the
  project keeps running. The conversation is resumed when the agent can
  resume; an agent that cannot resume starts afresh (the transcript stays on
  the server).
- New sessions see only your own agents again.

Clients learn of every change of trust through the server's event feed
(`project.changed`), so an editor or the web UI can update its listings.

## A complete example

This repository carries a code reviewer for the native driver. Put it in
`.agentcode/agents/reviewer.md` at the project root:

```markdown
---
name: Reviewer
description: Reviews the working tree. Never edits files.
driver: native
model: anthropic/claude-opus-5-5
permission_mode: plan
permissions:
  - { action: execute, resource: "git diff*",   effect: allow }
  - { action: execute, resource: "git status*", effect: allow }
  - { action: edit,    resource: "**",          effect: deny }
---
You review changes. Run `git status --short` and `git diff`, then list
anything that looks wrong, most serious first. Never edit files.
```

The model must come from a provider configured in **your** `config.toml`
([chapter 5](05-agents.md#model-providers-for-the-native-agent)); a project
cannot configure providers. In plan mode the agent may read but not edit
or run commands; its rules let it run `git diff` and `git status`, under the
limits [chapter 5](05-agents.md#permission-rules) explains.

The preview shows it as:

```
  reviewer  (.agentcode/agents/reviewer.md)
    driver: native
    name: Reviewer
    description: Reviews the working tree. Never edits files.
    runs: the driver's own program
    model: anthropic/claude-opus-5-5
    permission mode: plan
    has permission rules (allow, ask or deny actions)
```

Then:

```sh
agentcode projects trust
agentcode run --agent reviewer "Review what changed."
```

To try the mechanism without any model, a project can carry the echo agent
from [chapter 5](05-agents.md#acp-agents). Copy
[`examples/echo_acp.py`](examples/echo_acp.py) to `tools/echo_acp.py` in the
project and add `.agentcode/agents/echo.md`:

```markdown
---
name: Echo
description: Repeats the prompt. A test agent that lives in this repository.
driver: acp
command: ["python3", "tools/echo_acp.py"]
---
```

A session starts the command in the project directory, so the relative path
works for sessions. The preview shows `runs: python3 tools/echo_acp.py`;
after trusting:

```sh
agentcode run --agent echo "hello from the repository"
```

```
Echo: hello from the repository
```

Checking the agent is different: `agentcode agents --project . --probe` and
`agentcode doctor` start the command in the directory the server itself was
started in, not the project. Unless that happens to be the project, the
relative path is not found there, and `doctor` shows the agent with the
program's complaint (`can't open file '.../tools/echo_acp.py'`) although
sessions work.

## When to trust a project

Trusting a project lets the files in its repository define programs that
the server runs as you, with your files, your environment variables and your
sign-ins, every time you work in that project. It is the same decision as
running a script from that repository.

- **Trust** a repository you control, or one whose `.agentcode/` you have
  read and whose authors you would let run code on your machine.
- **Do not trust** a repository you have only just cloned, a pull request
  branch from someone you do not know, or anything whose preview lists
  commands you do not recognise. You can still work in an untrusted project
  with your own agents; nothing is lost but the project's definitions.
- **Read the problems list.** A setting the preview does not display can
  change which program runs. Open the file it names.
- **Look at `replaces`.** A project that redefines `claude`, `codex` or one
  of your agents changes what that familiar name runs in that project.
- **Check again after pulling.** Trust covers future versions of the files
  too. If `.agentcode/` changed in a pull, run `agentcode projects config`
  before your next session, and `agentcode projects untrust` if you do not
  like what you see.
- **Permission rules in a project's agent file are the project's rules,** not
  yours. They can allow as well as deny. A native agent still asks before
  writing inside `.git`, the project's `.agentcode/` or your configuration
  ([chapter 5](05-agents.md#paths-that-always-ask)), but a project agent's
  allow can let it run commands you would have been asked about.
