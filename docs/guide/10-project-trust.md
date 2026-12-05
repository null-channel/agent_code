# 10. A project's own configuration, and trusting it

A repository can carry agentcode configuration of its own: agents that suit
that code base, the MCP servers they use, and permission rules for the
native agent. Because those files can name programs that the server will run
as you, and can let an agent do things without asking you, the server
ignores them until you look at what they define and say that you trust the
project. This chapter explains what a project may define, how to read the
preview before trusting it, how to trust and stop trusting it, what changes
when you do, and what trust does not protect you from.

You can do all of it from the command line, from Neovim and from the web UI.
The command line is described first; [From Neovim](#from-neovim) and
[From the web UI](#from-the-web-ui) say how the same steps look there.

## What a project can carry

The files live in a directory `.agentcode/` at the project's root (the
directory the server knows as the project, as `agentcode projects` lists it):

| File | What it may define |
|------|--------------------|
| `.agentcode/config.toml` | `[agents.<id>]` tables, `[mcp.<name>]` tables and a `[permissions]` table, written exactly as in your own `config.toml` ([chapter 4](04-configuration.md)). |
| `.agentcode/agents/*.md` | Agent files, written exactly as your own ([chapter 5](05-agents.md#agent-files)). The file name without `.md` is the agent's id. |

Nothing else. A project's `config.toml` cannot set `[server]`, `[providers]`,
`[drivers]`, `[usage]`, limits or anything else: such a table is ignored and
shown as a problem in the preview. So a project can never change where the
server keeps its data, what it listens on, which model providers it uses or
which keys it reads.

What a project's files can do is still a lot:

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
- The `[permissions]` rules apply to every native session in the project,
  on your own agents too, and are checked after your own rules
  ([chapter 5](05-agents.md#the-order-rules-are-checked-in)). A project's
  `deny` makes the native agent stricter. A project's `allow` lets it act
  without asking you, and can relax a `deny` of yours for what it matches.

Some limits on what is read: the server reads files only from inside the
project root (a `.agentcode` directory, an `agents` directory or a file that
is a symbolic link leading outside the project is refused), at most 64 agent
files (the first by name), and no file larger than 128 KiB. Agent files
whose names start with `.` are skipped.

Trust also decides what the agents read from the repository themselves:

- The native agent reads the project's `AGENTS.md` into its instructions
  only in a trusted project.
- The Claude agent loads the project's own Claude Code configuration
  (`.claude/`, `CLAUDE.md`, `.mcp.json`) only in a trusted project
  ([below](#what-trust-covers-for-the-claude-agent)).
- Codex and ACP agents read whatever project files they read by their own
  rules; agentcode's trust does not change that.

## Until you trust it, it is ignored

Every project starts untrusted. Its `.agentcode/` files are not loaded, its
agents do not exist for the server, its permission rules do not apply, and
nothing in them runs. The command-line program tells you when it notices
such files:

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
an `[agents.lint]` table, an MCP server, three permission rules and a
`[server]` table it may not set:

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

Permission rules (for every session in this project; numbered in file order, the last rule that matches decides):
  ALLOW WITHOUT ASKING (2): agents may do these without asking you
    #1 execute cargo test*  (.agentcode/config.toml)
    #3 fetch https://docs.rs/*  (.agentcode/config.toml)
  deny:
    #2 edit secrets/**  (.agentcode/config.toml)

Problems:
  .agentcode/config.toml `server`: a project's configuration may only set [agents], [mcp] and [permissions]; `server` is ignored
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
  project. The model and permission mode are shown when set. An agent whose
  default mode is `full_access` or `auto` gets a `WARNING:` line, because it
  acts without asking you. An agent's own permission rules (the
  `permissions` of its file) are listed under it, those that allow first,
  in the same way as the project's: see
  [below](#reading-the-permission-rules) and the
  [complete example](#a-complete-example). If the server could not read one
  of them, the agent says `NOT ALL OF ITS RULES ARE LISTED` and names its
  file; read that file before trusting.
- **MCP servers** lists each server with the command it runs (`runs:`) and
  its working directory (`in:`), or the URL it connects to
  (`connects to:`), and whether it replaces one of your own.
- **Permission rules** lists the `[permissions]` rules of the project's
  `config.toml`, those that allow first. The section is left out when the
  file has none. See [below](#reading-the-permission-rules).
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
  a driver this server does not have is listed here too, and so is a
  permission rule that cannot be read (it is left out; the others apply).

Every value that comes from the project's files is printed on one line with
control characters shown as escapes (`\n`, `\u001b`), so a file cannot fake
lines of this listing or write to your terminal.

`agentcode --json projects config` prints the project and the preview as
JSON, with the same fields, the rules under `permission_rules`, and a
`digest` of exactly what was read ([below](#trusting-a-project)).

### Reading the permission rules

Each rule is shown as its number in the file, its action and its pattern.
Rules are grouped by what they decide:

- **ALLOW WITHOUT ASKING** comes first and is counted, because these are the
  rules that matter most when deciding whether to trust. An `allow` lets the
  native agent do something without asking you, in every session in the
  project, including sessions on your own agents. It is checked after your
  own rules, so it can undo a `deny` of yours for what it matches: a project
  that allows `git push*` lets the agent push even if your `config.toml`
  denies `git push*`. Only an agent file's rules (for a subagent, also its
  callers') and your own answers to requests come after it. Read each pattern as widely as it
  matches: `cargo test*` runs whatever the tests do, `make*` whatever the
  `Makefile` says, `cat*` reads any file the server can read
  ([chapter 5](05-agents.md#commands-execute)).
- **ask first** rules make the agent ask where it otherwise would not (for
  example in `accept_edits` mode).
- **deny** rules refuse. A project's `deny` is final: no agent file, saved
  answer or mode overrides it.

An agent's own rules are shown under the agent, grouped and numbered the
same way, under `ALLOW WITHOUT ASKING (n): this agent may do these without
asking you`. They apply to sessions on that agent only.

Within the project's rules the last one that matches decides, so a later
`allow` undoes an earlier `deny`; the numbers let you see the order. What
`execute`, `read`, `edit`, `fetch`, `mcp` and `task` patterns match is
explained in [chapter 5](05-agents.md#permission-rules).

The rules apply to native sessions only. Codex, Claude and ACP agents are not
given them.

## Trusting a project

```sh
agentcode projects trust [PATH] [--yes]
```

`trust` shows the same preview, then one line that counts what matters
most, then asks, with No as the default:

```
Summary: 2 agents; 4 allow rules act without asking (2 in the project's own rules, 2 in its agents' own rules); 0 agents default to full access or auto and do not ask you.

Trusting this project lets the files above define agents, the commands the server runs for them, their permission rules and MCP servers, for this project. Trust stays until you run `agentcode projects untrust`.

Trust this project? [y/N]
```

The summary counts the allow rules of the project and of its agents
together, and the agents that default to `full_access` or `auto`. It also
says so when an agent has a permission mode this version does not know, or
rules that are not all listed.

`y` or `yes` trusts it:

```
Trusted. The server now loads this project's own configuration.
```

Anything else, including an empty line, leaves it untrusted:

```
Not trusted. The project's own configuration stays ignored.
```

What you trust is exactly what you were shown. The preview carries a digest
of every byte of the files it read (values it does not display included),
and `trust` hands that digest to the server with your yes. If any of the
files changed after the preview was read, even by a comment, the server
refuses and changes nothing, and `trust` says:

```
agentcode: not trusting: the project's own configuration changed after it was shown; run `agentcode projects trust /home/you/code/proj` again to see it as it is now
```

Run it again to see the files as they are now and decide again.

Details:

- `PATH` defaults to the current directory. A directory no project holds is
  added as a project first.
- Without a terminal on standard input (a script, a pipe), `trust` prints
  the preview, refuses and exits with status 3. The message names the
  project's root, so the command it suggests trusts exactly the project you
  were shown:

  ```
  agentcode: not trusting: there is no terminal to confirm on; read the above and run `agentcode projects trust --yes /home/you/code/proj` to trust without asking
  ```

- `--yes` (`-y`) trusts without asking. It still prints the preview, and
  still trusts only what it printed. With `--json`, `trust` asks nothing,
  so it needs `--yes`.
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

For programs talking to the server directly: `project/config` answers with a
`digest`, and `project/trust` given that digest fails with the `conflict`
error (`not trusted: the project's own configuration (.agentcode/) changed
since it was previewed; ...`) when the files no longer match.

Trust belongs to the project, not to the files as they were when you
looked. The server reads a trusted project's files again whenever it works
out that project's agents, so later changes (your edits, a `git pull`, a
branch switch) take effect without a restart and without another question.
Trusting a project that has no `.agentcode/` yet also means that files added
later are loaded unseen. The server does tell you when it notices a change
([below](#when-the-configuration-changes-while-you-work)), but run
`agentcode projects config` again after pulling changes to `.agentcode/`
from someone else.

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
once the project is trusted, and over the network it needs the `operate`
scope as well as `read`.

In that project:

- `agentcode run --agent helper ...` and any client starting a session there
  can use the project's agents.
- An agent the project redefines (`mock` above) is the project's version
  for sessions started in that project. Other projects still see yours.
- MCP servers the project defines are given to the project's agents that
  name them, and replace your own servers of the same name for every agent
  working in that project.
- The project's `[permissions]` rules apply to every native session there
  whose agent starts from now on. A native session whose agent is already
  running keeps the rules it started with until its agent is restarted.
- The native agent reads the project's `AGENTS.md`, and the Claude agent
  loads the project's Claude Code configuration
  ([below](#what-trust-covers-for-the-claude-agent)).
- A native agent never writes into the project's `.agentcode/` directory
  (or its `AGENTS.md`) without asking you, in any mode except `full_access`
  (plan mode refuses it like any other write), and the project's own
  `allow` rules cannot change that. This holds in every project; it matters
  most in a trusted one, where the files are loaded again as they change
  and an agent could otherwise rewrite the rules it runs under.

## When the configuration changes while you work

Because a trusted project's files are loaded again as they change, the
server watches them around every turn, on every agent.

**A turn that changes them suspends trust.** The server notes the project's
own configuration when a turn starts and compares when it ends, however it
ends. If the files changed while the turn ran, in a project that was
trusted, the server withdraws trust at once, does not load the changed
files, and adds a warning to the session:

```
This turn changed project `proj`'s own agent configuration (.agentcode/), so the project is no longer trusted and the changed files are not loaded. To use them, review what it loads with `agentcode projects config /home/you/code/proj` and trust it with `agentcode projects trust /home/you/code/proj` (project/trust).
```

The server cannot tell who made the change: an edit you make yourself while
a turn is running suspends trust too. Review the files and trust the project
again; trusting loads them as they are then.

**A turn that was cut off** (the server or its session stopped while the
turn ran) is checked afterwards, when the server repairs the interrupted
turn (as it starts again, or when the session is next loaded). If the files
differ from when the turn started, trust is suspended in the same way. If
the server has no record to compare with, it suspends trust as well, saying
that it could not check:

```
This turn was cut off (the server or its session stopped) before agentcode could check whether it changed the project's own agent configuration (.agentcode/), so project `proj` is no longer trusted. To use its agents again, review what it loads with `agentcode projects config /home/you/code/proj` and trust it with `agentcode projects trust /home/you/code/proj` (project/trust).
```

**A change between turns is loaded, with a warning.** The server cannot tell
your own edit from something an agent left running, so a change made while
no turn of the session runs keeps trust and is loaded. It is not silent: the
next turn of every session in the project whose configuration changed since
its previous turn starts with a warning (also after a server restart):

```
Project `proj`'s own agent configuration (.agentcode/) changed since this session's previous turn. The project is trusted, so it is loaded as it is now. To see what it defines now, run `agentcode projects config /home/you/code/proj` (project/config); to stop loading it, `agentcode projects untrust /home/you/code/proj`.
```

These warnings are notices in the session: Neovim and the web UI show them
in the session's transcript, and `agentcode --json run` includes them in its
event stream (plain `agentcode run` prints only the agent's text).
`agentcode projects` shows a suspended project with `TRUSTED` `no`.

## What trust covers for the Claude agent

Claude Code reads configuration from the repository it works in: hooks in
`.claude/settings.json` (commands Claude Code runs by itself), permission
rules, plugins, MCP servers in `.mcp.json`, skills, commands and subagents
under `.claude/`, `CLAUDE.md` instructions and `.claude/settings.local.json`.
The Claude agent loads them according to agentcode's trust in the project:

| | Untrusted project | Trusted project |
|-|-------------------|-----------------|
| Your own Claude Code settings (`~/.claude/settings.json`, `~/.claude/CLAUDE.md`, your skills, commands and subagents) | loaded | loaded |
| The project's `.claude/settings.json`, its hooks, permissions and plugins | not loaded | loaded |
| `CLAUDE.md` in the project and its parent directories, `.claude/rules/` | not loaded | loaded |
| `.claude/settings.local.json`, `CLAUDE.local.md` | not loaded | loaded |
| MCP servers | only those agentcode gives the agent (its `mcp` list); none from `.mcp.json`, your own Claude Code configuration, plugins or claude.ai connectors | agentcode's, and Claude Code's usual ones |

So in an untrusted project Claude works without the project's instructions.
An agent's `setting_sources` setting ([chapter 5](05-agents.md#claude)) can
narrow what loads but never adds the project's files in an untrusted
project. Some inputs belong to you or your organisation and load either way:
managed policy settings, `~/.claude.json`, and Claude Code's auto memory.

Each time a Claude session's agent starts, it uses the trust as it is then.
When trust is withdrawn, a session whose agent started while the project was
trusted is restarted without the project's files before its next turn,
resuming the conversation.

## What trust does not protect against

Trust is not a sandbox. It decides one thing: whether files that came with a
repository may define agents, commands, MCP servers and rules before you have
looked at them. It does not limit an agent you are already running.

- **An agent allowed to run commands acts as you.** It can do anything you
  can: read your files, edit your own `~/.config/agentcode/config.toml`, or
  run `agentcode projects trust --yes` itself. Trust does not stop that;
  the agent's permission mode and rules do, as far as they go
  ([chapter 5](05-agents.md#commands-execute)).
- **A process an agent leaves running** can change the project's files after
  its turn has ended. The server cannot tell that from you editing them, so
  the change is loaded, with the warning
  [above](#when-the-configuration-changes-while-you-work), not refused.
- **Trust covers future versions of the files.** What you previewed is what
  you trusted at that moment; a `git pull` later changes it.
- **Codex and ACP agents** read their own project files by their own rules,
  trusted or not.
- **An untrusted project is still code you are working on.** Its build
  scripts, tests and git hooks run whenever an agent (or you) runs them.

The limits on a running agent are its permission mode and, for the native
agent, its permission rules. Use `plan` or `ask` mode with agents you do not
want acting unattended.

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
- **A session on one of your own or a built-in agent** whose agent started
  while the project was trusted (so it may be using the project's MCP
  servers, permission rules, a native agent's subagent definitions, or for
  Claude the project's `.claude/` files) is restarted on your agent as you
  configured it, before its next turn, so nothing from the project keeps
  running. The conversation is resumed when the agent can resume; an agent
  that cannot resume starts afresh (the transcript stays on the server).
- New sessions see only your own agents again.

Clients learn of every change of trust through the server's event feed
(`project.changed`), so an editor or the web UI can update its listings. The
event says why when it can: `trusted`, `untrusted`, `suspended` (a turn
changed the files) or `suspended_unchecked` (a turn was cut off), as well as
`added` and `removed`.

## From Neovim

The plugin has three commands for the project of the current directory
(`:help agentcode-trust` is the reference):

| Command | Does |
|---------|------|
| `:AgentCode project` | Shows whether the project is trusted and everything trusting it would load, in a window (`q` closes it). Asks nothing. |
| `:AgentCode trust` | Shows the same window and asks, with No as the default. |
| `:AgentCode untrust` | Asks, then withdraws trust. |

The window lists the files, each agent with its driver, the command line it
would run, the names of the environment variables it sets and what it
replaces, each MCP server with its command or URL, and the project's
permission rules. Problems come first and are highlighted, then the rules,
those that allow first under a highlighted heading. Under each agent come
that agent's own rules, grouped the same way, and a highlighted warning when
it defaults to full access or auto. The counts (allow rules of the project
and of its agents, agents that do not ask) stand at the top of the window,
again at its end, and at the start of the question. Text from the files is
shown inertly, nothing is shortened (long lines wrap, and a wrapped row
starts with `↪`), and values of environment variables and headers are never
shown.

When the preview is longer than the window, `:AgentCode trust` asks only
once you have scrolled it to the end: the first time it focuses the window
and says so; read it (`G` goes to the end) and run `:AgentCode trust` again.
After a yes it asks the server to trust exactly what the window showed, by
the preview's digest: if any file changed after it was shown, the server
refuses, nothing is trusted and the window shows the new state. A trusted
project's agents then appear in the agent pickers (`:AgentCode new` without
an agent, `:AgentCode agent`), marked `[project]`.

The plugin never asks about trust by itself. When the panel opens in a
project with its own configuration that is not trusted, it says so once per
Neovim session, and the panel header shows `project config not trusted
(:AgentCode project)`. When trust is withdrawn elsewhere (another editor,
`agentcode projects untrust`, or the server suspending it), the plugin says
so once. `:checkhealth agentcode` also reports whether the current project
is trusted. Over a remote connection whose token lacks the `admin` scope,
trusting is refused and the plugin tells you to run
`agentcode projects trust` on the server's machine instead.

## From the web UI

In the web UI ([chapter 7](07-remote.md#browsers) and the web UI's
[README](../../clients/web/README.md) say how to open it):

- In the sidebar, a project whose own configuration is not loaded carries a
  small **Not trusted** marker (**No longer trusted** after trust was
  withdrawn); clicking it opens the trust dialog. Clicking a project's name
  opens the project's page.
- The **project page** shows whether the project is trusted. An untrusted
  project with configuration of its own has a **Review and trust…**
  button. A trusted one shows its agents with where each comes from, what is
  loaded from its files as they are now, and a **Revoke trust** button.
- **Settings, Projects** lists every project with its state (`Trusted`,
  `Not trusted`, `Nothing to trust`) and the same buttons.
- Over a project's sessions and in the new-session dialog, a banner says
  when the project has configuration that is not loaded, with
  **Review and trust…**. If trust is withdrawn while the page is open (by
  you, elsewhere, or by the server after a turn changed the files), the
  banner says so.

The **Trust this project** dialog shows the preview (the project's agents,
the commands they run, MCP servers, permission rules and problems, every
value drawn exactly as it is) and never opens by itself. Allow rules come
first in a marked box. Each agent lists its own rules the same way, with a
**Will not ask** warning when it defaults to full access or auto, and the
line at the top of the dialog counts them. **Trust and load this
configuration** trusts exactly what the dialog showed, by the preview's
digest; if a file changed after it was shown, nothing is trusted, the dialog
says `The project's configuration changed since it was shown here, so
nothing was trusted.` and shows the new state to review. **Revoke trust**
asks before withdrawing trust. A connection whose token lacks the `admin`
scope cannot do either; the dialog shows the `agentcode projects` command to
run on the server's machine.

With the Vim keys, `:project`, `:trust` and `:untrust` do the same for the
project shown ([chapter 11](11-keyboard.md#commands)).

## A complete example

This repository carries a code reviewer for the native driver, and rules for
every native session in it. Put the agent in `.agentcode/agents/reviewer.md`
at the project root:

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

and the rules in `.agentcode/config.toml`:

```toml
[permissions]
rules = [
  { action = "execute", resource = "cargo check",  effect = "allow" },
  { action = "edit",    resource = "vendor/**",    effect = "deny" },
  { action = "fetch",   resource = "https://docs.rs/*", effect = "allow" },
]
```

The model must come from a provider configured in **your** `config.toml`
([chapter 5](05-agents.md#model-providers-for-the-native-agent)); a project
cannot configure providers. In plan mode the agent may read but not edit
or run commands; its rules let it run `git diff` and `git status`, under the
limits [chapter 5](05-agents.md#permission-rules) explains. The project's
rules let every native session in the project run `cargo check` and read
docs.rs without asking, and refuse edits under `vendor/`. Because a
project's rules come after the mode's defaults, that includes the reviewer:
plan mode refuses commands, but this project's `allow` lets even a planning
agent run `cargo check`. That is the kind of thing to notice in a preview.

The preview shows them as:

```
  reviewer  (.agentcode/agents/reviewer.md)
    driver: native
    name: Reviewer
    description: Reviews the working tree. Never edits files.
    runs: the driver's own program
    model: anthropic/claude-opus-5-5
    permission mode: plan
    its own permission rules (numbered in its order, the last rule that matches decides):
      ALLOW WITHOUT ASKING (2): this agent may do these without asking you
        #1 execute git diff*  (.agentcode/agents/reviewer.md)
        #2 execute git status*  (.agentcode/agents/reviewer.md)
      deny:
        #3 edit **  (.agentcode/agents/reviewer.md)

...

Permission rules (for every session in this project; numbered in file order, the last rule that matches decides):
  ALLOW WITHOUT ASKING (2): agents may do these without asking you
    #1 execute cargo check  (.agentcode/config.toml)
    #3 fetch https://docs.rs/*  (.agentcode/config.toml)
  deny:
    #2 edit vendor/**  (.agentcode/config.toml)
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

Checking the agent uses the same directory: `agentcode agents --project .
--probe` and `agentcode doctor` (run inside the project) start a project
agent's command in the project's root, and show `echo` as `available`.

The same relative command in an agent of your own configuration has no
project to be resolved in. The server does not start it to check it, since
it could be a different program in every directory, and says so:

```
mine    Mine    acp     your config  not checked: its command `tools/echo_acp.py` is relative: it is resolved in each session's own directory, so it is not started to check it here; give an absolute path to make it checkable
```

## When to trust a project

Trusting a project lets the files in its repository define programs that
the server runs as you, with your files, your environment variables and your
sign-ins, every time you work in that project, and lets its rules decide
what the native agent may do there without asking you. It is the same
decision as running a script from that repository.

- **Trust** a repository you control, or one whose `.agentcode/` you have
  read and whose authors you would let run code on your machine.
- **Do not trust** a repository you have only just cloned, a pull request
  branch from someone you do not know, or anything whose preview lists
  commands you do not recognise. You can still work in an untrusted project
  with your own agents; nothing is lost but the project's definitions.
- **Read the problems list.** A setting the preview does not display can
  change which program runs. Open the file it names.
- **Read every `allow` rule.** Each lets the native agent act without asking
  you, on your own agents too, and can undo a `deny` of yours. A broad
  pattern (`*`, `make*`, `cargo*`, `python*`) is as wide as the program.
- **Look at `replaces`.** A project that redefines `claude`, `codex` or one
  of your agents changes what that familiar name runs in that project.
- **Check again after pulling.** Trust covers future versions of the files
  too. If `.agentcode/` changed in a pull, run `agentcode projects config`
  before your next session, and `agentcode projects untrust` if you do not
  like what you see. The warning at the start of the next turn is a
  reminder, not a review.
- **Permission rules in a project's agent file are the project's rules,** not
  yours, as are those in its `config.toml`. They can allow as well as deny.
  A native agent still asks before writing inside `.git`, the project's
  `.agentcode/` or your configuration
  ([chapter 5](05-agents.md#paths-that-always-ask)) whatever the project's
  rules say, but a project's allow can let it run commands you would have
  been asked about.
