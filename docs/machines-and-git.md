# One list: computers, repositories, push

Status: designed 2026-12-07; built and merged 2026-12-08 (packages M0 to
M8, section 8). Section 10 says where what was built differs from the plan
and what was left for later. The user's guide is
[chapter 12](guide/12-computers-and-git.md).

What was asked for, in the owner's words: "I don't love 'switching between
computers' that I want to run on. I want to make this application git and
github native." "If you create a new project, it will make a new folder for
it and a github repo backing it. If you make a new project and provide it a
github or other provider git repo it will make the folder and pull the
code." "I want it to maintain connections with the remote machines, and this
should just be an option of 'where do you want to run this session'." "I
want all my work in one place, and to have the visibility of it all in one
place." "I don't really care 'where' it is running." "We should maintain the
ability to create a project without a git repo. I just want native support
so I don't have to pull the project on every machine I want to work on the
project."

Decided by the owner: the server on this computer keeps the connections to
the others; GitHub is reached through the `gh` program; a session has a Push
action, with a way to make it automatic.

## 1. Choices to check

Made while designing. On 2026-12-08 the owner changed choices 3 and 4 and
confirmed choice 6; the others are not yet confirmed.

1. **Other computers are reached over SSH only**, for now: the server runs
   `ssh <host> agentcode connect --stdio`, as `agentcode --ssh` does. A
   computer reached by a WebSocket address and a token can be added later
   without changing the shape (`MachineTarget` has room).
2. **New projects go in `~/code`** unless `[projects] dir` says otherwise.
   Each computer has its own setting.
3. **A new project from a name gets a GitHub repository when "Create
   GitHub repository" is checked** (changed 2026-12-08: the first build made
   a private one by default in the app). The box sits under the field where
   that computer has `gh`, starts unchecked, and stays as it was last left.
   Unchecked, the project is a local git repository with no remote, which
   is also the protocol's and the command line's default, so nothing is
   published by a caller that did not ask.
4. **Push commits everything, after showing it.** (Changed 2026-12-08: the
   first build pushed at the click.) In the app the Push button opens a
   dialog that lists the files to commit and the commits to push and takes
   the commit message; nothing happens until it is answered. The automatic
   push, the command line and Neovim ask nothing. When the session's working
   directory has uncommitted changes, a push commits all of them, with the
   message given or else the session's title, then pushes the branch. For a session in a worktree that is
   the session's own branch. For a session working in place it is whatever
   branch the project has checked out, and the commit takes every
   uncommitted change in the directory.
5. **Automatic push is a setting of the session** (`auto_push`), not of the
   project. The app remembers the last choice and starts new sessions with
   it.
6. **Before a session starts, the server fetches** (confirmed 2026-12-08), and fast-forwards the
   project's checkout when that is clean and only behind. It waits at most
   10 seconds and never fails the session over it. `[projects] fetch =
   false` turns it off.
7. **Code moves between computers only through the remote.** What is not
   committed and pushed on one computer is not on another.
8. **A computer that cannot be reached keeps its place in the list** only
   until this server restarts: what it last showed is kept in memory, not on
   disk.
9. **Usage numbers stay per computer.** `usage/*` answers for this server
   only.
10. **One hop.** A server relays the computers it was told about, not the
    computers those relay.
11. **The server switcher leaves the title bar.** Which server a window
    talks to stays in Settings, for the rare case.

## 2. The model

- A **machine** is another computer whose agentcode server this server
  relays. This server's own computer is not in the list; wherever a
  `machine_id` is optional, absent means here.
- A **project** is still a directory on one computer. What is new: it says
  which computer (`machine_id`) and which repository (`remote`, from its
  `origin`). Projects with the same `remote.key` are checkouts of one
  repository. Clients show them as **one project**, with the sessions of all
  of them under it. A project with no remote stands alone and runs only
  where its directory is.
- A **session** belongs to its project, so to that project's computer.
  Where a new session runs is a choice of checkout. When the repository has
  no checkout on the chosen computer yet, the client asks for one first
  (`project/create` with the remote's URL), then creates the session in it.

Nothing about a session or a project changes meaning. Every existing method
does on a relayed project or session what it does on a local one.

## 3. The relay (server)

**Connections.** The machines are kept in the store as one setting. For
each, the server keeps one connection, made with `ssh -T -o BatchMode=yes --
<host> <command> connect --stdio` (`command` defaults to `agentcode`), and
connects again with backoff when it is lost. `BatchMode` means a password
or host-key question fails instead of waiting for a terminal nobody has.
The end of what `ssh` printed becomes the machine's `detail`. The program
is `ssh` from `PATH`, or `AGENTCODE_SSH` when that is set (tests point it at
a script).

**What is listed.** When a machine connects, the server lists its projects
and sessions and subscribes to its server feed. `project/list` answers with
this server's projects and every machine's, each relayed one carrying
`machine_id`. `session/list` without a `project_id` pages through this
server's sessions and then each machine's; the cursor says where it is.
With a `project_id` it goes to the computer that has the project.

**Order.** With machines, the order of projects is this server's: it keeps
one list of project ids, local and relayed, and writes `position` on every
project from it. `project/reorder` takes ids from any computer.

**Routing.** A call goes to a machine when, in this order: its params have
`machine_id` (removed before it is passed on); its `session_id` is a relayed
session; its `project_id` is a relayed project. The connection's scope is
checked here first, the params are passed on as they came (with their
`idempotency_key`), and the answer comes back unchanged, except that a
`Project` in it gets its `machine_id` and `position`. Never passed on:
`initialize`, `ping`, `server/*`, `auth/*`, `telemetry/*`, `usage/*`,
`machine/*`.

**Events of a session.** The machine's messages are handled strictly in the
order they arrive. A `session/subscribe` for a relayed session is passed on;
when its answer arrives, the answer is queued on the asking connection and
that connection joins the session's receivers, at that point in the order.
Every event of the session that follows goes to every receiver, through the
connection's ordinary queue, so backpressure and `sync.lost` work as for a
local session. The machine sees one subscriber (this server) however many
clients watch. `session/unsubscribe` removes a receiver; the last one
unsubscribes from the machine. A `sync.lost` from the machine goes to every
receiver and empties the list.

**The server feed.** A machine's `session.created`, `session.changed`,
`session.deleted` and `project.changed` are published on this server's
feed, the project stamped. Its `agent.changed` is not: an agent has no
machine in its shape, so a client asks `agent/list {machine_id}` when it
needs a machine's agents.

**When a machine is lost.** Its status becomes `connecting` or
`disconnected` (`machine.changed`). Calls waiting on it, and new ones, fail
with `unavailable`. Every receiver of its sessions gets `sync.lost`. Its
projects and sessions stay listed as last seen. A client that gets
`unavailable` on a resubscribe waits for `machine.changed` instead of
retrying on a timer.

**When a machine connects, is lost for good, or is removed**, one
`machine.changed` is sent and nothing per project or session: clients list
again.

**One hop.** A machine's projects that carry a `machine_id` of their own
(it relays others) are left out, with their sessions and events.

**Old machines.** A machine whose server lacks this round's methods is
still relayed. Its `capabilities` say what it cannot do, and clients do not
offer it.

**Who may.** `machine/add` and `machine/remove` need `admin`: the server
will run `ssh` with what they give. Host and command are refused when they
begin with `-`, are empty, or hold white space or control characters.

## 4. Projects from a name or a repository

`project/create` (contract in `ac-protocol`, `methods/agents.rs`):

- **From a URL**: clone into `<directory>/<name>` and add it. It does not
  fail when the work is done already: an existing project with the same
  `remote.key` is returned; a directory that is already a clone of the
  repository is added.
- **From a name**: make `<directory>/<name>`. `repository` says what backs
  it: `github` (git, plus `gh repo create` as the signed-in account, private
  unless `visibility` says public, with one empty first commit pushed so
  other computers can clone it), `local` (git, no remote; the default) or
  `none` (a plain directory).
- When `git` or `gh` fails the call is `invalid_state` with the end of the
  program's output in `data.detail`, a directory the call made is removed,
  and nothing is added.

**The remote of a project** is read from the checkout when the server
answers (`git config remote.origin.url`), never stored.

- `url`: for `http` and `https`, any user name and password are dropped; for
  other forms a password is dropped and the user kept (`git@`).
- `key`: host in lower case, a port only when it is not the scheme's
  default, `/`, then the path without a leading `/`, a trailing `/` or a
  final `.git`. The scp form (`git@host:path`) is read as SSH. A remote
  that is a directory gives its absolute path without a final `.git`. The
  path's case is kept.

**Every `git` or `gh` run that can reach the network** has no terminal and
may not ask: `GIT_TERMINAL_PROMPT=0`, `GIT_SSH_COMMAND` with `BatchMode=yes`
unless the user set one, standard input closed, a time limit (clone 15
minutes, fetch 10 seconds, push 2 minutes), and the process group stopped
when it runs out. Credentials in a URL never reach a log, an error or an
event.

**`gh`** is found on `PATH`, or is `[projects] gh`. The server never reads
`gh`'s token or configuration; it runs the program and reads its exit and
output. `capabilities.projects.github` says only that the program was found.

**Fetch before a session** (choice 6): on `session/create` in a project
with an `origin`, `git fetch origin`; then, when the checkout is clean, on
a branch that tracks one, and strictly behind it, `git merge --ff-only`. A
worktree session branches after that.

**Configuration** (`[projects]`, new table): `dir` (default `~/code`), `gh`
(default `gh`), `fetch` (default true).

## 5. Push

- `workspace/status {session_id}`: branch, `origin`, uncommitted files,
  commits ahead and behind the remote's copy of the branch. Local only.
  With `detail` (added 2026-12-08) it also lists the files a push would
  commit and the commits it would send, for the app's Push dialog.
- `workspace/push {session_id, message?}`: commit everything uncommitted
  (`git add -A`), push the branch to `origin` under its own name. Never
  forced. `conflict` while a turn runs, and when the remote has commits the
  branch lacks.
- `workspace/pull_request {session_id, title?, body?, draft?}`: push, then
  `gh pr create`, or the pull request already open for the branch. Needs a
  remote on `github.com` and a branch that is not the default one.
- `auto_push` in a session's config (`session/set_config`): after each
  turn, when there is something to commit or push, the server does what
  `workspace/push` does. The setting is the server's: a driver never gets
  it, and it survives whatever config a driver reports back.
- Every push, asked for or automatic, ends in a durable `workspace.pushed`
  event in the session, with `error` when it failed. That is how an
  automatic push that failed is seen.

A push runs on the session's actor, so it never overlaps a turn.

## 6. Contract

In `ac-protocol`; the store and the driver interface do not change.

| What | Change |
|------|--------|
| `MachineId` | new id, prefix `mch_` |
| `Machine`, `MachineTarget`, `SshTarget`, `MachineStatus` | new |
| `Project` | `remote?: {url, key}`, `machine_id?` |
| `ServerCapabilities` | `projects: {create, github}`, `machines`; `workspace.push` |
| `SessionConfig` | `auto_push?` |
| `machine/list`, `machine/add`, `machine/remove`, `machine/connect` | new |
| `project/create` | new |
| `workspace/status`, `workspace/push`, `workspace/pull_request` | new |
| `agent/list`, `agent/probe`, `project/add`, `project/browse` | `machine_id?` |
| `machine.changed` (server), `workspace.pushed` (session, durable) | new events |
| `unavailable` (-32008) | new error, `data.machine_id` |

## 7. Clients

**The app (web and desktop).**

- The bar lists one project per repository. Its sessions are those of all
  its checkouts, newest first. A session on another computer names it under
  its title (changed 2026-12-08, section 10: the first build named no
  computer anywhere). A session whose computer is not connected is dimmed
  and says so when opened.
- "Run on" sits with agent, model and effort where a session is started. It
  lists this computer and the connected machines; those that have the
  project come first. The default is where the project's newest session
  ran, else this computer when it has the project. Choosing one without the
  project clones it there first, then starts the session. The agents shown
  are that computer's.
- New project: one field. A name makes a new project; something `git clone`
  would take (a URL, `git@…`) clones it; a path (`/…`, `~/…`) adds the
  existing directory with suggestions as today. Under it, a "Create
  GitHub repository" checkbox (section 1, choice 3). Behind `⋯`: private or
  public for that repository, or local git or none without it; the
  directory; the computer.
- A session's changes get a Push button. Behind its `⋯`: "Push after every
  turn" and "Open pull request". The button says what there is to do
  ("Commit 3 files and push") and shows a failed push. Since 2026-12-08 it
  and "Open pull request" open a dialog first (section 1, choice 4).
- Settings > Computers: the machines, their status, add (an SSH host) and
  remove. The server switcher leaves the title bar; which server the window
  talks to stays in Settings.
- A project's menu acts on all its checkouts for archive; trust and remove
  are per checkout, on the project's settings page.
- Keys: `:push`, `:pr`, `:computers`.

**CLI.** `agentcode machines [add <host> [--name] [--command] | remove
<name>]`; `agentcode projects create <name|url> [--github|--local|--none]
[--public] [--dir] [--on <machine>]`; `--on <machine>` wherever a session is
started; `agentcode push <session>` and `agentcode pr <session>`; the
computer is shown in the session and project lists.

**Neovim.** The lists show the computer of a session that is not on this
one; `:AgentCode new` takes `on=<machine>`; `:AgentCode push` and
`:AgentCode pr`. Files of a session on another computer are not opened
locally (architecture.md, O4).

## 8. Work packages

M0 (the lead): the contract of section 6, the generated files, the stubs
the others fill in, `docs/protocol.md`.

First round, in parallel on M0:

| Package | What | Paths |
|---------|------|-------|
| M1 | The relay: machines, connections, routing, lists, events, order | `crates/ac-server/src/relay/`, `src/dispatch/machines.rs`; and the places it hooks in: `src/dispatch/mod.rs`, `src/dispatch/projects.rs` (list, reorder), `src/dispatch/sessions.rs` (list), `src/server/mod.rs`, `src/launch.rs`, `src/lib.rs`; `crates/ac-server/tests/relay*.rs` |
| M2 | Git: remotes, create and clone, fetch, status, push, pull request, auto push, `[projects]` | `crates/ac-workspace`; in `crates/ac-server`: `src/dispatch/project_create.rs`, `src/dispatch/push.rs`, `src/server/projects.rs`, `src/services/`, `src/actor/`, `src/config/`; `crates/ac-server/tests/git_*.rs` |
| M3 | The TypeScript client: machines, projects grouped by repository, `unavailable`, the new calls | `packages/client` |

Second round, in parallel once the first is merged:

| Package | What | Paths |
|---------|------|-------|
| M4 | The bar by repository, the title bar, Settings > Computers, the new-project field | `clients/web/src/app` except what M5 has |
| M5 | "Run on" where a session starts | `clients/web/src/app/project/`, `clients/web/src/app/sidebar/NewSessionDialog.tsx`, `clients/web/src/common/prompt/` |
| M6 | Push, automatic push, pull request | `clients/web/src/features/review/` |
| M7 | CLI, and `unavailable` in the Rust client | `crates/ac-cli`, `crates/ac-client` |
| M8 | Neovim | `clients/nvim` |

Then the lead: a walk in a real browser with two servers, the desktop
walks, the guide, the status page.

## 9. Not in this round

- Machines reached by WebSocket and token.
- What a machine last showed, kept across a restart of this server.
- Usage across machines.
- Creating a repository on a host other than GitHub; cloning from any host
  works with the user's own git credentials.
- Moving uncommitted work between computers.
- Installing agentcode on a machine from here.

## 10. As built

Where the code differs from the sections above, and what was found while
building.

**The relay.**

- A machine sees this server as the caller, with this server's scopes. The
  method table is checked before a call is passed on; `agent/probe` also
  asks for `operate` inside its handler when the agent is the project's
  own, so a probe that names a project on another machine needs `operate`
  here. One that names only the machine passes with `read`.
- Section 3 took several subscribes over the one connection to be free.
  They are not: every `session/subscribe` makes the machine's server drop
  the events it had queued for this server. When a later subscribe is
  answered, a receiver that is behind the answer's `last_seq` gets
  `sync.lost` and resubscribes; the others get the answer's items in
  progress as `item.updated` with their whole body. Durable events are
  still sent once.
- A client connection that closes stops receiving at once, and the machine
  is told to stop sending a session nobody else receives.
- `machine/remove`: the receivers of its sessions get `sync.lost`, and calls
  waiting on it get `unavailable`. A machine whose server is this server is
  refused.
- `project/reorder` writes the merged index as the local store's positions.
  A `project.changed` this server publishes for its own project still
  carries the store's position; answers and the relay's own events carry
  the merged one.
- A session id this server has not seen is looked for in its own store,
  then asked of the connected machines, before `not_found`.

**Git.**

- The `[projects]` table is read into the server's limits
  (`config.limits.projects`), with the three time limits beside it.
- A `local` project gets no first commit; a `github` one does, because `gh`
  needs something to push.
- The pull request open for a branch is found with `gh pr list --state
  open`, not `gh pr view`, which also returns closed ones.
- The automatic push runs after a turn that completed, not one that was
  interrupted or failed. A push refused before it ran (a turn is running,
  the directory is not a repository) leaves no `workspace.pushed`.
- Network git runs with the user's own configuration, hooks and filters
  (Git LFS needs them). Only reading a project's remote for `Project.remote`
  runs with them off. A clone that is not of a directory is limited to the
  `file`, `git`, `http`, `https` and `ssh` transports.
- A failed `project/create` removes its target and then the directories
  above it that it created, each only while empty.

**The app.**

- The server's default name is the computer's host name, which is what Run
  on and the new-project options show for this computer.
- The one new-project field suggests directories once a path is typed, not
  while it is empty.
- The Push dialog lists what `workspace/status` returns with `detail`. A
  computer running a build from before 2026-12-08 returns the counts only,
  and the dialog then shows those without the lists. `:push <message>` and
  `:pr <title>` skip the dialog: the person has said what they want.
- "Create GitHub repository" and the repository option behind Options are
  shown only while the field could be a new project's name, not for a path
  or a repository to clone.
- Settings > Computers is listed only when the server relays.
- The app says where things are (2026-12-08). The first build named no
  computer in the bar or on a session, from "I don't really care where it
  is running". Trying it with a second computer, the owner could not tell
  where that computer's code was: "I could not see anything that stated
  what machine it was on." Now a session on another computer names it in
  the lists ("Codex on devbox"), an open session ends its header line with
  its computer once the server has others, and a project's page lists each
  checkout with its computer and directory. A server with no other
  computers shows none of this.
- Settings > Projects still lists each checkout (trust is per checkout),
  with its computer; archiving one there archives the repository's other
  checkouts with it, as the bar's menu does.
- A project's settings page offers Remove per checkout when there are
  several. `project/remove` refuses a checkout that has sessions, and the
  app has no way to delete those yet.

**Left for later.**

- The last push is not in a session's snapshot or in `workspace/status`. An
  automatic push that failed while no client was watching is not shown when
  the session is opened later; the button still says there is work to push.
  An optional `last_push` on `WorkspaceStatusResult` would cover it.
- `SessionSummary` has no `machine_id`; clients join through the project.
- A machine's `agent.changed` is not relayed, so the agents listed for
  another computer are as of the last time they were asked for.
- A push runs on the session's actor: while it runs (two minutes at most)
  the session answers nothing else.
- The status cannot tell "ahead and behind" before a push: the button
  offers Push and the server's refusal is shown.
