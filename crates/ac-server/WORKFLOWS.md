# Session workflows

Open **Settings → Workflows** in the web or desktop app with an admin
connection. Each computer runs its own workflows. Connect directly to
the server you want to edit. **An admin can set programs that run as the
server user.** Grant this scope only to people you trust with that access.

The editor saves the `workflows` table in the **server user's**
`$XDG_CONFIG_HOME/agentcode/config.toml` (default
`~/.config/agentcode/config.toml`). Changes take effect immediately.
It rewrites that table, including any comments inside it, preserving
unrelated settings. It refuses stale edits and symlinked config files.
Restart after editing the file by hand. A project's `.agentcode/config.toml`
cannot set workflows, even if you trust that project.

## Run a workflow in a session

Choose a session and open **Workflows** beside **Changes**. Check the
branch and path, select **Run**, review the steps and confirm **Run workflow**.
Manual commands run without starting a model turn. They use the files on
disk, including uncommitted edits. Sessions in separate worktrees build
different checkouts. In-place sessions share a checkout.

The session header and sidebar show queued and running workflows, including
automatic runs. The indicator updates every two seconds while the app is
visible and clears when the last run ends. The agent can still be idle
while a workflow runs.

Use **Add workflow → Custom command** to add a button for all sessions of
the current project. Enter the executable and its arguments separately.
For example, use `/usr/bin/env` with arguments `npm`, `run` and `build`.
Trust the project before running workspace commands. The server checks
trust again before each step. **Manage workflows** opens the server settings.

For Agentcode on Linux, the two presets use the checkout's build tools.

- **Build & install** runs `just install` and `just install-desktop`.
  This replaces the server user's CLI and desktop app. Wait for success,
  then reopen the app when the server is idle.
- **Install test copy** builds the desktop app and sidecar and adds
  **Agentcode Test · <last eight characters of session ID>** to the app
  launcher. Run it once in each session you want to compare. Each copy
  has a separate socket, settings and session database. It still runs as
  your user and can access your files and credentials. Rebuilding updates
  that session's copy. Its launcher is
  `$XDG_DATA_HOME/agentcode-tests/<session ID>/launch` (default data home
  `~/.local/share`). Pass `--cli` followed by arguments to use its CLI.

The Workflows tab follows the current session's queued and running steps
and shows success or the failed step. Runs of the same button queue in order.
Wait for the turn to end before starting a workflow. Further session activity
can interrupt a multi-step workspace workflow before the next step.

## Build a workflow

- **Edit push rule** controls when agentcode archives sessions after pushing.
- **Commit, push and archive** adds a button to Changes for when you finish
  a session. Choose a project or leave it available to all projects, then
  select **Save workflow**. The button appears when there are changes to
  commit and an origin remote. Review the files and outgoing commits, edit
  the commit message if needed, then confirm.
- **Run tests after a turn** starts with `just check` in the session workspace.
  Choose one project and its test command. The preset applies only to successful
  turns. Trust is checked before every workspace command. Only enable this for
  projects where you are comfortable executing code the agent just wrote.
- **New workflow → Session button** creates an action you run from Changes.
  The first enabled button matching the project takes the primary spot. The
  menu keeps the ordinary Push action and any further buttons. Review the
  steps before choosing **Run workflow**. This also requires the operate scope.

Commands in one workflow run in order. A nonzero exit, launch error or timeout
stops the sequence. You can finish a manual action with **Archive session**.
A successful turn can archive only outside Git repositories. Archiving is
skipped if the session changed or became busy during the workflow. Tests run
independently of automatic pushes and do not prevent them.

The **Commit, push and archive** button uses the same Git operation as Push.
It archives only after the new commit reaches `origin/main`.
It leaves the session open if either step fails or there is nothing to
commit. A rejected push leaves the commit local. You can fix the problem
and use ordinary **Push** to send it. The server's **After a push** rule
applies to ordinary pushes independently of this button.

To configure this button by hand, use the following standalone manual action.
It cannot be combined with commands or a separate archive step.

```toml
[[workflows.hooks]]
name = "Commit, push and archive"
on = ["manual"]
commit_push_archive = true
```

Refresh Settings to see the latest result per workflow. Results are in memory
and reset on restart. Editing, disabling or deleting a hook cancels that
hook's active and queued commands. Other workflows continue.

For example, replace the project id below with the one on your server.

```toml
[[workflows.hooks]]
name = "Test project"
on = ["turn.completed"]
when = { "/data/turn/status" = "completed" }
project_id = "prj_example"
workspace = true
command = ["/usr/bin/env", "cargo", "test", "--workspace"]
next_commands = [["/usr/bin/env", "pnpm", "test"]]
timeout_secs = 600

[[workflows.hooks]]
name = "Finish session"
on = ["manual"]
archive = true
```

`disabled = true` pauses a hook. A manual hook receives a JSON object with
`type` set to `manual`, `session_id` and `ts`. It has no event filters.
A project filter matches only events with a session in that project.

## Deploy from the vault

Choose **Settings → Workflows → Deploy** to add a manual project button.
It can push one existing Docker image, run one remote script over SSH, or do
both in that order. When both are selected, a failed push stops the workflow.
The server runs the actions directly. It never starts a local checkout script
or a new agent turn for a deployment. The workflow records only secret names,
targets and status. Keep credentials out of names, script paths and image tags.

1. Use a trusted project with an active [sandbox](NONO.md). Restart the
   server after enabling the sandbox. Deployments require a Linux server with
   Landlock ABI 9 or newer to isolate host sockets. Stop older workers first.
2. Open **Project settings → Sandbox → Manage project secrets**, or
   **Settings → Secrets** for an organization. In **Use for**, choose
   **DigitalOcean registry push only** or **SSH deployment only**.
   You can also move an existing DigitalOcean token with **Move to registry
   only**. Remove the old proxy grants and stop existing proxies first.
   Moving a project entry can uncover an inherited entry with its old name.
   Rotate any credential that might already have been disclosed.
3. For a push, build and review the image separately. The server uses the
   tagged image currently in the local Docker Engine, regardless of which
   worktree is open. Use a unique release tag. Check that the daemon user can
   access the root-owned `/var/run/docker.sock` and Engine API v1.44.
   The trusted Docker Engine receives the token for this push. There is
   no Docker login file, environment variable or registry credentials
   endpoint exposed to the agent. Use a token scoped to the registry.
4. For SSH, import a dedicated OpenSSH private key without a passphrase.
   Keep the source file outside agent-accessible directories. Verify the
   host key independently and add it to the server user's `known_hosts`.
   Use a restricted account and a forced command on the remote host.
   The server uses `/usr/bin/ssh-agent`, `ssh-add` and `ssh`, a private
   temporary socket under the server config directory and strict host key
   checking. It ignores SSH config and disables agent forwarding. The
   script must be an absolute remote path without arguments. Set up any
   registry pull permissions separately on that host.
5. Choose the project, select saved entries and save. In the session's
   **Workflows** tab, review every target and select **Run workflow**.
   Running requires admin and operate scopes over a local, SSH or TLS
   connection. Each step has its own timeout. Stopping the local client
   cannot undo a push or guarantee a remote script stopped.

**Isolation matters.** The vault trusts the server user, OS keyring, Docker
Engine and OpenSSH tools. A separate unsandboxed agent, admin connection or
workflow running unreviewed code with the same privileges can undermine these
protections. Keep those privileges and the daemon's files and sockets away
from untrusted code. Use a separate OS account or machine for untrusted
workloads. Never put deployment credentials in images or build contexts.

For example, a manually configured workflow can reference `docr:publish`
and `ssh:release` by their names within each category.

```toml
[[workflows.hooks]]
name = "Deploy"
on = ["manual"]
project_id = "prj_example"
timeout_secs = 300

[workflows.hooks.deployment.push]
secret = "publish"
image = "registry.digitalocean.com/team/app:v1"

[workflows.hooks.deployment.ssh]
secret = "release"
host = "app.example.org"
port = 22
user = "deploy"
script = "/usr/local/bin/deploy"
```

## Archive after a push

In a session worktree, **Commit and push** and **Push** fetch `origin/main`,
rebase the session commits onto it, and push directly to `main` without
force. The session keeps its local branch. If the rebase conflicts, the
server aborts it and leaves your commits on that branch. **Open pull request**
and **Push after every turn** still push the session branch. In-place
sessions push the checked-out branch.

By default, **Commit and push** archives a session when its new commit
reaches `origin/main`. Pushing a feature branch or opening a PR keeps the
chat visible. Starting another turn in an archived chat brings it back to
the active lists. You can also choose **Unarchive**.

Choose which pushes qualify with `archive_after_push`.

```toml
[workflows]
archive_after_push = "commit_and_push"
```

| Value | Eligible pushes |
| --- | --- |
| `"commit_and_push"` (default) | A manual push creates a commit and sends work |
| `"manual"` | A manual push sends work, including existing commits |
| `"all"` | A manual push or **Push after every turn** sends work |
| `"never"` | Leave the session open after a push |

A failed push or a push with nothing to send leaves the archive flag alone.
Direct pushes to main save the archive and the push event together. The
server skips sessions with outstanding requests or items in progress.

For a qualifying branch push or a PR opened or found through agentcode
(unless the rule is `never`), the server remembers the published commit.
During maintenance (every ten minutes by default), it checks local Git
history. A fetch must have brought the exact commit into `origin/main`.
The checkout must still be clean on the same branch and commit. Further
session activity, including a new turn or an explicit unarchive, cancels
the pending archive. Maintenance makes no network requests for this check.
Squash and rebase merges that replace the commit need manual archiving.

The two-week inactivity rule applies only outside Git repositories.

Only pushes through agentcode count. Git commands run directly in a terminal
or by an agent's shell tool do not produce `workspace.pushed`.

## Run your own programs

Add a `[[workflows.hooks]]` entry for each command. For example, record
successful turns locally and run your own program when the agent needs
an answer.

```toml
[[workflows.hooks]]
on = ["turn.completed"]
when = { "/data/turn/status" = "completed" }
command = ["/bin/sh", "-c", "umask 077 && cat >> completed-turns.jsonl"]

[[workflows.hooks]]
on = ["request.opened", "request.resolved"]
command = ["/home/me/bin/request-notifier", "--quiet"]
timeout_secs = 10
```

The first example writes the full turn event to `completed-turns.jsonl` in
the configuration directory. Replace the second program with your own.
A hook runs once per matching event. `on` takes a list of event names or
`["*"]` for all events. Optional `when` keys are JSON pointers into the
event. Each field must exist and equal the configured string, number or
boolean. For example, `when = { "/data/pushed" = true }` selects pushes
that sent work. This includes the push step of a pull request. The event
omits `automatic` for manual pushes.

| Area | Events |
| --- | --- |
| Sessions | `session.created`, `session.updated`, `session.changed`, `session.deleted` |
| Turns | `turn.started`, `turn.completed`, `turns.rewound`, `checkpoint.created` |
| Messages, reasoning, plans and tools | `item.started`, `item.delta`, `item.updated`, `item.completed` |
| Questions and permissions | `request.opened`, `request.resolved` |
| Usage and limits | `usage.updated`, `rate_limit.updated` |
| Git | `workspace.pushed` |
| Server | `agent.changed`, `project.changed`, `machine.changed` |

The server starts the absolute executable in `command[0]` with the remaining
arguments as written. Its working directory defaults to the user's config directory.
It receives one newline-terminated JSON [protocol event](../../docs/protocol.md)
on standard input, with `type`, `scope`, `ts`, `data`, and where applicable
`session_id` and `seq`. Standard output and error are discarded.

The program gets `AGENTCODE_EVENT`, plus `AGENTCODE_SESSION_ID`,
`AGENTCODE_PROJECT_ID`, `AGENTCODE_AGENT_ID` and `AGENTCODE_WORKSPACE` for
session events when available. It inherits only `HOME`, `PATH`, `USER`,
`LANG`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_RUNTIME_DIR`.

**Treat event fields and workspace contents as untrusted.** Hooks run
with the server user's privileges. Keep scripts outside repositories and
avoid evaluating input as shell code. Events may contain prompts, tool
output or other sensitive data. Limit subscriptions to what you need and
avoid triggering the same event from your hook.

## Delivery

Hooks observe live protocol events across drivers, even with no clients
subscribed. Startup repairs can emit new events. Replays, relayed copies
and connection-specific `sync.lost` notifications never trigger commands.

Each hook runs in order, independently of other hooks and the agent.
Commands have 30 seconds by default (`timeout_secs` accepts 1–3600).
The server stops the process group on timeout or exit. Failures are logged
and never veto the underlying operation. Delivery is best effort. Each
hook queues up to 128 events, with a shared 32 MiB event budget. Overflow
drops new events and logs a warning. Streaming deltas can arrive rapidly.
There are no retries, and pending jobs can be lost on shutdown.
