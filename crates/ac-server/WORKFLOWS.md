# Session workflows

Set workflows in the **server user's** `$XDG_CONFIG_HOME/agentcode/config.toml`
(default `~/.config/agentcode/config.toml`) and restart the server. Each
computer runs its own workflows. A project's `.agentcode/config.toml`
cannot set them, even if you trust that project.

## Archive after a push

By default, **Commit and push** archives the session when it creates a
commit and successfully sends it. The session leaves the active lists.
You can still open it and choose **Unarchive**. To change that behavior,
pick one value for `archive_after_push`.

```toml
[workflows]
archive_after_push = "commit_and_push"
```

| Value | Archive when |
| --- | --- |
| `"commit_and_push"` (default) | A manual push creates a commit and sends work |
| `"manual"` | A manual push sends work, including existing commits |
| `"all"` | A manual push or **Push after every turn** sends work |
| `"never"` | Leave the session open after a push |

A failed push, a push with nothing to send, and the intermediate push in
**Open pull request** leave the archive flag alone. The server skips sessions
with outstanding requests or items in progress. It saves the archive and
the push event together. The normal two-week inactivity rule is independent.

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
arguments as written. Its working directory is the user's config directory.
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
