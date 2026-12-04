# 5. Agents

An **agent** is what you pick when you start a session. Each agent runs on a
**driver**, the code that knows one kind of agent program. agentcode has
these drivers:

| Driver | Runs |
|--------|------|
| `codex` | the Codex CLI you installed (`codex app-server`) |
| `claude` | the Claude Code you installed, through a small Node program (the Claude driver) |
| `acp` | any agent that speaks the Agent Client Protocol over standard input and output |
| `native` | agentcode's own agent loop, calling a model provider you configure |
| `ext` | a driver you write yourself ([chapter 6](06-drivers.md)) |

## The agents you get without configuration

| Agent id | When it is offered |
|----------|--------------------|
| `codex` | always |
| `claude` | always |
| `native` | when `[drivers.native] model` names a model of a configured provider ([below](#model-providers-for-the-native-agent)) |
| `mock` | when the server runs with `AGENTCODE_MOCK_DRIVER=1` or `--mock` |

An agent that is offered is not necessarily ready. `agentcode agents` shows
each agent's state, and `agentcode agents --probe` checks again, for example
after you install an agent or sign in.

## Session titles

A session names itself. At once it takes the first line of your first
prompt, up to 60 characters. Then the agent's own title replaces that when
one arrives, usually within seconds of the first turn. The web and desktop
apps do not ask for a title when you start a session; to change one, use
"Rename…" in the session's menu. A title you gave is never replaced.

| Agent | Where its title comes from | What it costs |
|-------|----------------------------|---------------|
| Codex | The name Codex gives its thread, when it gives one; otherwise one small request of its own on your Codex account, on the cheapest model the account lists | That request, shown in the usage numbers as a row of its own (a session title, not a turn) |
| Claude | The title Claude Code gives the session | Nothing extra |
| Native | One small request of its own to the session's model, or to `title_model` | That request, as a usage row of its own |
| ACP agents | The title the agent sends, when it sends one | Nothing extra |

When an agent sends no title, the session keeps the one taken from your
prompt.

Where an agent makes a request of its own (Codex and native), two settings
of the agent control it: `titles = false` turns the request off, and
`title_model` names the model. An `[agents.codex]` table replaces the
built-in agent, so it needs `driver` and `name` as well:

```toml
[agents.codex]
driver = "codex"
name = "Codex"
titles = false
```

## Where an agent comes from

`agentcode agents` says where each agent comes from in its `ORIGIN` column:

| Origin | Defined by |
|--------|------------|
| `built in` | agentcode itself: the agents in the table above. |
| `your config` | an `[agents.<id>]` table in your `config.toml`, or an agent file in `~/.config/agentcode/agents/`. |
| `project` | a trusted project's own `.agentcode/` files. Such an agent exists only for sessions in that project ([chapter 10](10-project-trust.md)). |

An agent of yours with the id of a built-in one replaces it everywhere; a
project's agent with the id of one of yours, or of a built-in one, replaces
it in that project only. `agentcode agents --project DIR` shows the list as
one project sees it.

Everything an agent program does runs as you, on the server's machine, in the
session's project directory, with the server's environment.

### Codex

What it needs:

- The Codex CLI, as `codex` on the server's `PATH`.
- Codex signed in, the way you normally sign in: run `codex login` in a
  terminal. agentcode uses that sign-in (a ChatGPT account or an API key) and
  has no login of its own.

When Codex is missing or not signed in, the agent's state says so:

```
Codex is not installed or not on PATH. Install it (for example `npm install -g @openai/codex`) or set `command` in the agent's settings.
Codex is not signed in. Run `codex login` in a terminal.
```

Settings, all optional, in an `[agents.<id>]` table with `driver = "codex"`:

| Key | Default | Meaning |
|-----|---------|---------|
| `command` | `"codex"` | The Codex program: a string, or a list of the program and arguments. |
| `args` | `["app-server"]` | The arguments that follow `command`. |
| `codex_home` | Codex's own default | Sets `CODEX_HOME` for Codex, so this agent uses another Codex configuration and sign-in. |
| `env` | none | Extra environment variables, as a table. |
| `request_timeout_secs` | 120 | How long to wait for any answer from Codex. |
| `titles` | `true` | Whether to ask Codex for a title for each new session ([Session titles](#session-titles)). |
| `title_model` | the cheapest model your account lists | The model that makes the title. |

For example, a second Codex agent with a separate configuration directory:

```toml
[agents.codex-work]
driver = "codex"
name = "Codex (work)"
codex_home = "/home/you/.codex-work"
```

Permission modes Codex enforces: `ask`, `plan`, `auto`, `full_access`. It
has no mode that allows edits while asking before commands, so
`accept_edits` is not offered.

### Claude

What it needs:

- **The Claude driver, built.** `just build` builds it
  ([chapter 1](01-install.md)); `agentcode doctor` shows where it was found.
- **Node 18 or newer** to run the driver (`node` on the server's `PATH`, or
  `[drivers.claude] node`).
- **Claude Code**, as `claude` on the server's `PATH`, or named with the
  `path` setting.
- **Claude Code signed in.** Run `claude` in a terminal and sign in there.

The Claude agent runs the Claude Code you installed, unmodified, and uses
whatever it is signed in with: a Claude account, an `ANTHROPIC_API_KEY` in
the environment, or Bedrock, Vertex or Foundry through Claude Code's own
environment variables. agentcode has no Claude login, never reads, stores or
forwards Claude Code's credentials, and passes the server's environment to
Claude Code unchanged. That means an environment variable reaches Claude
Code only if it is set where the server starts ([chapter 1](01-install.md)).

When something is missing, the agent's state says what:

```
the Claude driver is not built: /home/you/code/agentcode/drivers/claude/dist/main.mjs does not exist; build it with `just build` in the agentcode source checkout, or set AGENTCODE_CLAUDE_BRIDGE or [drivers.claude] bridge to its main.mjs
Claude is not installed: no `claude` program on PATH. Install it as described at https://code.claude.com/docs/en/setup, or set `path` in the agent's settings.
Claude is installed but not signed in. Run `claude` in a terminal and sign in there.
```

Settings, all optional, with `driver = "claude"`:

| Key | Default | Meaning |
|-----|---------|---------|
| `path` | `claude` on `PATH` | The Claude Code program to run. |
| `file_checkpointing` | `true` | Lets a rewind restore files as well as the conversation. |
| `setting_sources` | all, in a trusted project; `"user"` only in any other | Which Claude Code settings files load: a list of `"user"`, `"project"`, `"local"`. |

Claude Code reads configuration of its own from the repository it works in:
`.claude/settings.json` (with hooks, which are commands Claude Code runs by
itself, permission rules, plugins and MCP servers), `.mcp.json`, skills,
commands and subagents under `.claude/`, `CLAUDE.md` and
`.claude/settings.local.json`. The Claude agent loads those only in a
project you trust ([chapter 10](10-project-trust.md#what-trust-covers-for-the-claude-agent)).
In any other project it loads your own Claude Code settings (`~/.claude/`)
and nothing from the repository, not even its `CLAUDE.md`, and starts only
the MCP servers agentcode gives it. `setting_sources` can narrow that further
but never add `"project"` or `"local"` in a project you have not trusted.

The Claude agent refuses any setting that looks like a credential (a key
whose name contains `api_key`, `token`, `secret`, `password`, `auth`,
`cookie` and the like, or a value that looks like an Anthropic API key), and refuses an `env`
setting: there is no way to hand it a credential through agentcode.

```toml
[agents.claude]
driver = "claude"
name = "Claude"
path = "/home/you/.local/bin/claude"
```

Permission modes Claude enforces: `ask`, `accept_edits`, `plan`, `auto`,
`full_access`.

### Native

The native agent is agentcode's own loop. It calls a model provider directly
and runs its own tools: `read`, `write`, `edit`, `glob`, `grep`, `bash`,
`web_fetch`, `todo`, `question` (asks you a question), `task` (runs another
native agent as a subagent, offered only when one is defined), and the tools
of the MCP servers it is given. A
tool whose action a rule denies outright is not offered to the model at all.
It needs a
configured provider ([below](#model-providers-for-the-native-agent)). The
built-in `native` agent exists when `[drivers.native] model` is set; agent
files can use the native driver either way.

In a project you trust ([chapter 10](10-project-trust.md)) it reads the
project's `AGENTS.md`, when there is one, into its instructions. In any other
project it does not: the file comes with the repository, and its text would
steer the model.

Permission modes it enforces: `ask`, `accept_edits`, `plan`, `full_access`
(it has no classifier of its own, so no `auto`). It is also the only driver
that enforces permission rules ([below](#permission-rules)).

## Agent files

An agent file defines an agent in Markdown: settings in a front matter block
between `---` lines, and the agent's instructions in the body. Put it in
`~/.config/agentcode/agents/`. The file name without `.md` is the agent's id:
`tidy.md` defines the agent `tidy`.

A project can carry agent files of its own in `.agentcode/agents/`, written
the same way. The server ignores them until you trust the project;
[chapter 10](10-project-trust.md) explains how, and what to check first.

### A native agent

This is a complete, working agent file for the native driver. It looks at the
working tree and summarises it, may run `git status` and `git diff` without
asking, asks before any other command, and may never edit files:

```markdown
---
name: Tidy
description: Looks at the working tree and reports what changed. Never edits.
driver: native
model: anthropic/claude-opus-5-5
effort: low
permission_mode: ask
permissions:
  - { action: execute, resource: "git status*", effect: allow }
  - { action: execute, resource: "git diff*",   effect: allow }
  - { action: edit,    resource: "**",          effect: deny }
---
You look after a repository. When asked, run `git status --short` and
summarise what changed in one or two sentences. Never edit files.
```

It needs the `anthropic` provider from
[the provider section](#model-providers-for-the-native-agent). Restart the
server, then:

```sh
agentcode agents
```

```
ID      NAME    DRIVER  ORIGIN       STATE      NOTES
...
tidy    Tidy    native  your config  available
```

```sh
agentcode run --agent tidy "What changed?"
```

The agent runs `git status --short` without asking (the first rule allows
it) and answers. The same agent with no rules would stop and ask first.

The front matter keys every driver understands:

| Key | Meaning |
|-----|---------|
| `driver` | `native`, `claude`, `codex`, `acp` or `ext`. May be left out when the file replaces an agent of the same id; it then keeps that agent's driver. |
| `name` | Display name. Default: the id. |
| `description` | One sentence about the agent. |
| `model` | The model new sessions start with. For the native driver it is required, written `provider/model`; the agent does not fall back to `[drivers.native] model`. |
| `effort` | The reasoning effort new sessions start with. Native: `low`, `medium`, `high`, `xhigh`, `max`. |
| `permission_mode` | The permission mode new sessions start with. |
| `mcp` | A list of names from `[mcp]` in `config.toml`: the MCP servers this agent gets. |

Every other key is passed to the driver as the agent's settings. For the
native driver these are:

| Key | Meaning |
|-----|---------|
| `permissions` | A list of permission rules ([below](#permission-rules)). |
| `mode` | Whether the `task` tool of other native agents may run this agent as a subagent: `subagent` or `all` (yes), `primary` (no, the default). The agent is listed for you to start either way. |
| `limits` | A table: `max_model_calls` (per turn, default 100; the turn then ends with stop reason `max_turns`), `max_output_tokens` (per model request), `context_tokens` (the context budget before older turns are summarised; default about 90% of the model's window), `keep_recent_turns` (turns kept word for word when summarising, default 2). |
| `titles` | Whether to ask the model for a title for each new session ([Session titles](#session-titles)). Default `true`. |
| `title_model` | The model that makes the title, written `provider/model`. Default: the session's model. |

The native driver rejects a setting it does not know, naming it, when a
session opens.

### What applies when the file names another driver

An agent file for `claude` or `codex` is a preset for that agent:

- `model`, `effort` and `permission_mode` set what new sessions start with.
- The body is added to the agent's own system prompt.
- `mcp` servers are passed on.
- Other keys are that driver's settings (for example `path` for Claude).
- `permissions` rules are **not** enforced: those agents enforce only their
  own permission modes. `agentcode agents` says so in its NOTES column:
  `permission rules not enforced by this driver`. The same holds for the
  `[permissions]` rules in your `config.toml` and in a project's
  ([below](#rules-in-configuration-files)): they reach only the native
  agent.

```markdown
---
name: Careful Claude
description: Claude in plan mode, with house rules.
driver: claude
permission_mode: plan
---
Before changing anything, explain the plan in three bullet points.
```

For `acp` and `ext` the file's other keys are the same settings a config
table takes, so `command` goes in the front matter.

Agent files and `[agents.*]` tables can define the same id; the file wins.
A file that cannot be read (bad front matter, an unknown `mcp` name) is
skipped, and `agentcode doctor` lists it as an `agent file` warning. (For a
project's files, `agentcode projects config` shows such a file as
`not loaded`, with the reason.)

## Permission rules

Permission rules decide, for the native driver, whether an action goes ahead,
asks you, or is refused. A rule has three parts, and nothing else:

```yaml
- { action: execute, resource: "git diff*", effect: allow }
```

| Part | Values |
|------|--------|
| `action` | `read` and `edit` (files; the `read`, `glob` and `grep` tools read, `write` and `edit` edit), `execute` (a command line, the `bash` tool), `fetch` (a URL, the `web_fetch` tool), `mcp` (an MCP tool, written `server:tool`), `task` (running another agent, by its id). |
| `resource` | A pattern; how it is matched depends on the action, below. |
| `effect` | `allow` (go ahead), `ask` (ask you), `deny` (refuse). |

Rules can be written in three places: your own `config.toml`, a trusted
project's `.agentcode/config.toml` (both as a `[permissions]` table,
[below](#rules-in-configuration-files)) and an agent file (as
`permissions` in its front matter, [above](#a-native-agent)).

### The order rules are checked in

Rules are checked **last match wins**, over these layers in order:

1. the defaults of the session's permission mode
   ([below](#the-defaults-of-each-mode));
2. the rules in your own `config.toml`;
3. the rules in the project's `.agentcode/config.toml`, only while the
   project is trusted;
4. for a subagent started with the `task` tool, the rules of each agent that
   started it: only their `deny` and `ask` decisions count, so a subagent
   cannot do what its caller's file forbids;
5. the agent file's `permissions`;
6. rules saved when you answered **always allow** (kept per project);
7. answers of **allow for this session**.

So within one layer, and from one layer to the next, the last rule that
matches an action decides. When no rule matches, the agent asks.

Two exceptions to "last match wins":

- **A `deny` from your rules or the project's rules is final.** When the
  last of the rules in layers 1 to 3 that matches an action is a `deny` from
  your file or the project's file, nothing later overrides it: not an agent
  file's `allow` (however exactly it names the resource), not an "always" or
  "for this session" answer, and not `full_access` mode. An agent file can
  make an agent stricter than your configuration, never looser.
- **A mode's own `deny`** (`plan` mode refuses edits and commands) is not
  lifted by an "always" or "for this session" answer, but a rule in a file
  may lift it: a planning agent may still be allowed `git diff`.

Note what the order means for a project: a trusted project's rules come
after yours, so a project's `allow` can relax a `deny` of yours for what it
matches. With your `{ action = "fetch", resource = "*", effect = "deny" }`
and a project's `{ action = "fetch", resource = "https://docs.rs/*", effect
= "allow" }`, fetches from docs.rs go ahead in that project. That is one
reason to read a project's `allow` rules before trusting it
([chapter 10](10-project-trust.md#reading-the-permission-rules)).

A rule set denying an action outright (an `execute` `*` deny, say) also takes
that tool away: the model is not offered it at all.

### Rules in configuration files

Your own `~/.config/agentcode/config.toml` and a project's
`.agentcode/config.toml` take the same table:

```toml
[permissions]
rules = [
  { action = "execute", resource = "git push*", effect = "deny" },
]
```

`rules` is a list of rules written as TOML inline tables, in the order they
are checked. The table takes no other key.

- **Your rules** apply to every native session, in every project, trusted or
  not. The server reads them when it starts, like the rest of your
  `config.toml`; restart it after editing them. A malformed rule (an unknown
  action or effect, a missing `resource`, a pattern that is not a valid
  glob, a key other than the three) stops the server from starting, naming
  the rule:

  ```
  agentcode: /home/you/.config/agentcode/config.toml: `permissions.rules[0]`: rule 1 ({ action = "execute", effect = "forbid", resource = "rm *" }): unknown effect `forbid` (allow, ask or deny)
  ```

- **A project's rules** apply to the native sessions in that project, and
  only once you trust the project ([chapter 10](10-project-trust.md)).
  `agentcode projects config` lists them before you decide. A malformed rule
  in a project's file is left out and shown under `Problems`; the others
  still apply.

Both are read when a session's agent starts. A session whose agent is already
running keeps the rules it started with until its agent is restarted (the
server restarts it, for example, when it has been idle, or when the server
itself restarts). Withdrawing trust in a project restarts its sessions
without the project's rules before their next turn.

These rules reach **only the native agent**. Codex, Claude and ACP agents
are not given them; what limits those agents is their own permission mode
([below](#permission-modes-by-agent)) and their own configuration: Codex's
sandbox and approval settings, Claude Code's permission settings in
`~/.claude/` (and the project's `.claude/` once you trust the project), an
ACP agent's own modes.

A complete `~/.config/agentcode/config.toml` with rules, for a native agent
on the Anthropic API:

```toml
[providers.anthropic]
kind = "anthropic"
api_key = { env = "ANTHROPIC_API_KEY" }

[drivers.native]
model = "anthropic/claude-opus-5-5"

[permissions]
rules = [
  # Commands that only look at the repository: go ahead.
  { action = "execute", resource = "git status*", effect = "allow" },
  { action = "execute", resource = "git diff*",   effect = "allow" },
  { action = "execute", resource = "git log*",    effect = "allow" },
  # Never, whatever an agent file says.
  { action = "execute", resource = "git push*",   effect = "deny" },
  { action = "execute", resource = "rm *",        effect = "deny" },
  { action = "read",    resource = "**/.env",     effect = "deny" },
  { action = "mcp",     resource = "github:delete_*", effect = "deny" },
  # Documentation the agent may read without asking.
  { action = "fetch",   resource = "https://docs.rs/*", effect = "allow" },
]
```

With it, every native session may run `git status`, `git diff` and `git log`
and read docs.rs without asking; it is refused `git push`, `rm`, reading a
`.env` file anywhere in the project and any `delete_` tool of an MCP server
named `github`, even when an agent file allows them; everything else
follows the session's mode. A project you trust can still relax the three
denies for what its own `allow` rules match, as explained above.

A complete `.agentcode/config.toml` for a Rust project, which applies once
the project is trusted:

```toml
[permissions]
rules = [
  { action = "execute", resource = "cargo check",  effect = "allow" },
  { action = "execute", resource = "cargo test*",  effect = "allow" },
  { action = "edit",    resource = "vendor/**",    effect = "deny" },
  { action = "edit",    resource = "migrations/**", effect = "ask" },
  { action = "fetch",   resource = "https://crates.io/*", effect = "allow" },
]
```

In that project native sessions run `cargo check` and `cargo test` without
asking, never edit anything under `vendor/`, ask before editing a migration
even in `accept_edits` mode, and read crates.io without asking. Note that
`cargo test*` lets the agent run whatever the tests it just wrote do
([what a prefix allow does not promise](#commands-execute)); a project's
file can carry `[agents.*]` and `[mcp.*]` tables beside `[permissions]`.

### Paths: `read` and `edit`

The resource is a path glob. A relative pattern is taken relative to the
project, so `**` means anything in the project, `src/**` everything under
`src`, and `/**` any path at all; `*` stays within one directory. A `deny`
or `ask` pattern matches regardless of case (on a case-insensitive file
system `SECRETS/key` is `secrets/key`); an `allow` matches case exactly.

The `grep` and `glob` tools check every file they would list or search
against the read rules and skip the ones they deny, so a search cannot
reveal a file you denied reading. The `edit` tool refuses a file whose
reading is denied.

### Paths that always ask

Some paths are protected whatever the patterns say:

- **Anything inside a git directory** (a path component `.git`, in any case):
  reading there asks, and so does writing. A repository's configuration can
  hold tokens, and can make git run commands (hooks, filters) the next time
  agentcode or you run git.
- **Writing a file named `HEAD`**, or anything inside a directory shaped like
  a git directory (holding `HEAD` and `objects`), asks: git recognises a
  repository by that shape, not by its name.
- **Writing the agent's own configuration** asks: anything under a
  `.agentcode` directory (a project's own agents, settings and rules), and
  wherever the project's `.agentcode` leads when it is a symbolic link; the
  project's `AGENTS.md`; your configuration directory
  (`~/.config/agentcode`); and the native driver's state directory (which
  holds the saved "always allow" rules). Otherwise an agent could widen its
  own rules. This holds in every project, trusted or not.

Mode defaults, `**` and `/**`, and `allow` rules from an agent file or a
project's configuration never cover these paths; `accept_edits` asks for
them like any other mode. What lifts the protection is your own answer for
that exact path (allow for the session, or always allow), an `allow` in your
own `config.toml` whose pattern names the protected part itself (`.git`,
`.agentcode`, `AGENTS.md` or the directory; for a `HEAD` file, a pattern
naming the path without `*`), or the `full_access` mode. `plan` mode refuses
such writes as it refuses any write.

### Commands: `execute`

The resource is the command line, which the native driver reads the way
bash does: it splits it into simple commands at `;`, `&&`, `||`, `|`, `&`
and newlines, and looks inside `$( … )`, backquotes, `<( … )`, subshells,
`if` and `while` bodies, `bash -c` and `eval` strings, `find -exec`, and
commands behind wrappers such as `env`, `sudo`, `xargs`, `nice` or
`timeout`. It never runs or expands anything to do so. Rules apply to each
simple command.

**What a prefix allow covers.** A pattern ending in a word and `*`, such as
`git diff*`, allows that word followed by nothing or by a space: `git diff`
and `git diff --stat HEAD~1`, not `git difftool`. It allows a line only when
every simple command in it is allowed, and only when a command has nothing
the pattern cannot account for. Each of these asks under `git diff*`:

- another command in the line: `git diff; make`, `git diff && rm -rf build`;
- an expansion or substitution: `git diff $(cat list)`, `git diff $REF`;
- a redirection that writes a file: `git diff > out.patch` (redirections to
  `/dev/null` and between the standard streams, such as `2>&1`, are fine);
- a variable assignment in front: `GIT_EXTERNAL_DIFF=./x git diff`;
- an argument that turns a reading command into one that writes files or
  runs other commands: `git diff --output=FILE`, `git diff --no-index`,
  `git -c …`, `find -exec`, `sed -i` or a `sed` script with `e` or `w`,
  `awk` programs that call `system` or write files, `sort -o`, `curl -o`
  and others. Such an argument is allowed only when the pattern spells it
  out: `sort -o sorted.txt *` allows `sort -o sorted.txt in.txt`.

A glob that could expand to an option asks too (`ls *` under `ls*`), while
one that cannot (`ls src/*.rs`) is fine. In `plan` mode a command the
pattern cannot cover is refused rather than asked, since the mode refuses
commands.

**What a prefix allow does not promise.** It does not limit the command's
other arguments. `cat*` reads any file the server can read, anywhere on the
machine. A command that runs the project's own files (`make`, `cargo test`,
`npm test`) runs whatever the agent last wrote into them. Prefer exact
rules (`git diff --stat`, `cargo check`) where you can, and allow
general-purpose programs (`cat`, `find`, `xargs`, `python`) only if you
would let the agent do anything they can do.

**A deny is a guard rail, not a sandbox.** A `deny` (or `ask`) for a command
is checked against every simple command in the line, including those in
substitutions, `bash -c` strings and behind wrappers, with leading
assignments removed and the program also taken by its base name and in
lower case. So with `rm *` denied, ` rm -rf build`, `\rm -rf build`,
`/bin/rm -rf build`, `env rm -rf build`, `x=1 rm -rf build`,
`sudo rm -rf build` and `echo build | xargs rm -rf` are all refused. A line
whose program is only known when bash runs it (`$(echo rm) -rf build`,
`{rm,-rf} build`, `/bin/r? -rf build`) asks instead of slipping past. But
any program can start any other: `python3 -c 'import shutil;
shutil.rmtree("build")'`, a script the agent wrote, or a `Makefile` target
does what `rm` does without the word `rm` appearing. No rule over command
text sees that. If an agent may run arbitrary programs, a command deny
cannot contain it; use `plan` or `ask` mode, or run the agent where it can
do no harm.

A line the reader cannot account for (a `case` statement, a function
definition, unclosed quotes) is allowed only by a plain `*` allow, and only
when no rule other than the mode's defaults denies or asks for a command;
otherwise it asks.

### URLs: `fetch`

The resource is a URL pattern, matched part by part:
`scheme://host[:port][/path]`.

- In the host, `*` matches within one label: `https://*.github.com/*`
  matches `api.github.com`, but not `github.com`, `a.b.github.com` or
  `attacker.example/.github.com`. `**.` matches any number of labels
  (`https://**.example.org/*` matches `example.org` and `a.b.example.org`).
  A host of just `*` matches any host.
- Without a port the URL must use the scheme's default port;
  `http://localhost:3000/api/*` names one.
- In the path `*` does cross `/`: `https://docs.rs/*` is everything on
  docs.rs. Without a path only the root matches.
- A URL carrying a user name or password is never matched by an `allow`.
- A `deny` or `ask` pattern is matched more broadly (any port when it names
  none, any path when it has none, the path without case), so it covers
  more than the same pattern would as an `allow`.

Fetching a **private address** (loopback such as `localhost` and
`127.0.0.1`, link-local, private ranges, cloud metadata addresses such as
`169.254.169.254`) is refused, without asking, unless an `allow` names that
host literally: `http://localhost:3000/*` allows a local development server
on port 3000, but neither `*`, nor a host glob, nor `full_access` mode
reaches a private address. Host names are not looked up before a fetch is
allowed, and a public name that turns out to resolve to a private address is
refused when the request connects.

### `mcp` and `task`

For `mcp` (`server:tool`) and `task` (an agent id), `*` matches any text:
`github:*` covers every tool of the `github` server.

### The defaults of each mode

For the native driver:

| Mode | Reads | Edits | Commands | Fetches, MCP tools | Other agents (`task`) |
|------|-------|-------|----------|--------------------|-----------------------|
| `ask` | allowed in the project, asked outside | asked | asked | asked | allowed |
| `accept_edits` | allowed in the project, asked outside | allowed in the project, asked outside | asked | asked | allowed |
| `plan` | allowed in the project, asked outside | refused | refused | asked | allowed |
| `full_access` | allowed | allowed | allowed | allowed | allowed |

Two things hold in every mode but `full_access`, whatever the table says:
the [paths that always ask](#paths-that-always-ask) ask (or are refused in
`plan`), and a fetch of a private address is refused unless a rule names the
host, in `full_access` too.

A native permission request offers **Allow once**, **Allow for this
session**, **Always allow** and **Deny**.

### Permission modes by agent

| Mode | Meaning | Codex | Claude | Native | ACP |
|------|---------|:-----:|:------:|:------:|:---:|
| `ask` | ask before edits and commands | yes | yes | yes | if the agent has it |
| `accept_edits` | edits allowed, commands ask | no | yes | yes | if the agent has it |
| `plan` | read-only | yes | yes | yes | if the agent has it |
| `auto` | the agent's own sandbox or classifier decides | yes | yes | no | if the agent has it |
| `full_access` | no prompts | yes | yes | yes | if the agent has it |

A mode an agent does not offer is never imitated by answering its requests
automatically.

## ACP agents

Any agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com)
(version 1) over standard input and output can be used with three lines in
`config.toml`:

```toml
[agents.myagent]
driver = "acp"
command = ["my-agent", "--acp"]
```

`command` is the program and its arguments (a list, or one string split on
spaces); use whatever starts your agent in ACP mode. The agent runs in the
session's project directory. agentcode acts as the ACP client: it serves the
agent's file reads and writes and its terminals within the project, and
turns the agent's permission requests into requests you answer.

Optional settings:

| Key | Default | Meaning |
|-----|---------|---------|
| `env` | none | Extra environment variables, as a table. |
| `auth_method` | the agent's first method that needs no secret | Which of the agent's sign-in methods to use when it asks to authenticate. |
| `permission_modes` | common mode ids | Which of the agent's mode ids enforces each permission mode, for example `{ ask = "default", plan = "plan", full_access = "yolo" }`. |
| `system_prompt` | `"append"` | `"replace"` makes an agent file's body replace the agent's system prompt instead of adding to it, when the agent supports both. |
| `startup_timeout_secs` | 60 | How long starting the agent and opening a session may take. |
| `request_timeout_secs` | 30 | How long other calls to the agent may take. |
| `cancel_grace_secs` | 10 | How long to wait for the agent to end an interrupted turn. |

A test agent shows how little is needed. This Python program answers every
prompt by repeating it:

```python
#!/usr/bin/env python3
"""A minimal ACP agent: it answers every prompt by echoing its text."""
import json
import sys


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    msg = json.loads(line)
    method, rid, params = msg.get("method"), msg.get("id"), msg.get("params", {})
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "protocolVersion": 1,
            "agentCapabilities": {"loadSession": False},
            "authMethods": [],
        }})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": rid, "result": {"sessionId": "echo-1"}})
    elif method == "session/prompt":
        text = " ".join(b.get("text", "") for b in params["prompt"] if b.get("type") == "text")
        send({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": params["sessionId"],
            "update": {"sessionUpdate": "agent_message_chunk",
                       "content": {"type": "text", "text": "Echo: " + text}},
        }})
        send({"jsonrpc": "2.0", "id": rid, "result": {"stopReason": "end_turn"}})
    elif rid is not None:
        send({"jsonrpc": "2.0", "id": rid,
              "error": {"code": -32601, "message": "method not found"}})
```

```toml
[agents.echo]
driver = "acp"
command = ["python3", "/home/you/echo_acp.py"]
```

```sh
agentcode run --agent echo "hello over ACP"
```

```
Echo: hello over ACP
```

Standard ACP reports how full the context is and the running cost, but not
tokens per turn, so most ACP agents show fewer usage numbers than the other
drivers.

## Model providers for the native agent

The native driver calls model APIs directly. Configure one or more providers
in `config.toml`, each under a name of your choice:

```toml
[providers.anthropic]
kind = "anthropic"
api_key = { env = "ANTHROPIC_API_KEY" }

[providers.openai]
kind = "openai"
api_key = { file = "/home/you/.config/agentcode/openai.key" }

[providers.local]
kind = "openai_compatible"
base_url = "http://127.0.0.1:11434/v1"
```

| `kind` | API |
|--------|-----|
| `anthropic` | the Anthropic Messages API |
| `openai` | the OpenAI Responses API |
| `openai_compatible` | any server that speaks OpenAI-style Chat Completions: Ollama, llama.cpp, vLLM, OpenRouter and similar. Needs `base_url`. |

Models are named `provider/model`, where `provider` is your name for the
provider: `anthropic/claude-opus-5-5`, `local/qwen3-coder`. The model list
comes from each provider's own list of models.

API keys come from an environment variable (`{ env = "NAME" }`, read from the
server's environment when it starts) or a file (`{ file = "/path" }`) that
only you can read (`chmod 600`). They are never stored in the database. A
provider without `api_key` sends no key, which suits local servers.
[Chapter 4](04-configuration.md) lists every provider key and option.

To get the built-in `native` agent, name a default model:

```toml
[drivers.native]
model = "anthropic/claude-opus-5-5"
```

Cost figures for native sessions are estimated from list prices in a model
catalog built into the program; a model the catalog does not list gets no
cost figure. `agentcode models refresh URL` replaces the catalog with one you
download ([chapter 3](03-cli.md)).
