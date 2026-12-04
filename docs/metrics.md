# agentcode: usage and telemetry

Status: agreed 2026-11-29.

Two different things, kept apart in code, in configuration and in every UI:

| | Usage | Telemetry |
|---|-------|-----------|
| What | What your agents consumed and produced | How the software is used |
| For whom | You | The project maintainers |
| Where it lives | Your server's database | Sent to the project, if you opt in |
| Default | Always on | Off |
| Contains prompts, code, paths | It sits beside them in your database | Never |

## 1. Usage

### 1.1 The six numbers

Every client shows the same six, with the same names and the same
definitions. There are no scores, no indexes and no derived ratings.

| Number | Definition |
|--------|------------|
| **Tokens in / out** | How much text the model read and wrote, in the model's own units. Cached input is shown separately because it is billed differently. |
| **Cost** | What the turn cost in US dollars, with a label saying where the figure came from. |
| **Time** | How long the turn took, split into time the agent was working and time it was waiting for you. |
| **Turns and tool calls** | How many prompts you sent and how many actions the agent took. |
| **Changes** | Files changed, lines added and lines removed, measured between the checkpoints before and after the turn. |
| **Context** | How full the model's working memory is, as a share of its limit. Shown live. |

### 1.2 Honest cost

A cost figure always carries one of three labels:

| Label | Meaning |
|-------|---------|
| reported | The agent or provider gave the figure. |
| estimated | Tokens multiplied by the list price in the bundled model catalog. |
| not available | The agent reports neither cost nor enough tokens to estimate. Shown as a dash, never as zero. |

When the agent runs on a subscription (`billing: subscription`), the cost is
still estimated from the catalog's list prices and shown as "about $X at API
prices (included in subscription)". The figure comes first, so it stays
readable where the space is narrow. An estimate is never displayed as an
exact charge.

A number an agent does not report is shown as a dash. The agent list tells you
up front how much each agent reports (`usage` and `cost` capabilities in
[agents.md](agents.md)).

### 1.3 Storage and rollups

One row per turn in `usage_turn`:

```
turn_id, session_id, project_id, agent_id, driver, model, started_at,
tokens_input, tokens_output, tokens_cache_read, tokens_cache_write, tokens_reasoning,
cost_amount, cost_currency, cost_source, billing,
duration_total_ms, duration_working_ms, duration_waiting_ms,
tool_calls, files_changed, lines_added, lines_removed
```

Every total anywhere is a `SUM` over these rows, grouped by session, project,
agent, model or day. `usage/turns` returns the rows behind any total, so a
figure can always be traced to the turns that produced it. Background model
calls (a session title an agent makes with a request of its own, compaction)
are recorded as rows with a `purpose` column so they are counted and visible
instead of hidden. Their tokens and cost add to every total. They are not
counted in `turns`, carry no context, durations, tool calls or changes, and
have no `turn_id`; `usage/turns` lists them with their purpose.

Three members of a total are not plain sums, and the UI says so where it
matters:

- Context is the latest value, not a sum.
- Files changed counts a file once for each turn that touched it.
- Billing is the rows' common value, or `mixed` when they differ.

A turn undone by a revert stays counted, because its tokens were spent.

### 1.4 Where you see it

| Place | Shows |
|-------|-------|
| Neovim statusline | agent state, model, context share, session cost |
| `:AgentCode usage`, desktop Usage page | totals by day, agent, model, project; drill down to turns |
| `agentcode usage --since 7d --by agent` | the same table in a terminal |
| `agentcode usage export --format csv` | the raw rows |

Usage data never leaves the server. It is deleted with the session unless
`usage.keep_after_delete = true`.

## 2. Telemetry

### 2.1 Behaviour

- Off by default. Nothing is collected or queued while it is off.
- Turning it on is one explicit action: `agentcode telemetry enable`, or the
  switch in desktop settings.
- It asks once. `agentcode setup` and the first desktop launch ask one time,
  with No as the default answer. Neovim never asks. A declined prompt is never
  shown again.
- `DO_NOT_TRACK=1` or `AGENTCODE_TELEMETRY=off` forces it off regardless of
  the setting.
- Only the server sends. Clients contain no analytics code, no crash reporter
  and no third-party SDK.
- At most one report per day: a single small JSON document of counts for the
  previous day.
- The endpoint is a build-time default that can be overridden or emptied in
  config. With no endpoint, nothing is sent and preview still works. The
  receiving service is a separate project and is not in this repository; this
  repository contains only the sender and the report format.

### 2.2 You can read everything

| Command | Shows |
|---------|-------|
| `agentcode telemetry status` | on or off, why, endpoint, time of last report |
| `agentcode telemetry preview` | exactly the JSON the next report would contain |
| `agentcode telemetry log` | every report ever sent from this server, kept locally |
| `agentcode telemetry reset-id` | replaces the random install id |

The same four are in desktop settings and in `:AgentCode telemetry`.

### 2.3 What a report contains

```jsonc
{
  "schema": 1,
  "install_id": "8c1f...",        // random, not derived from anything, resettable
  "day": "2026-11-29",
  "version": "0.1.0",
  "os": "linux", "arch": "x86_64",
  "clients": {"editor": 1, "desktop": 1, "web": 0, "cli": 0, "other": 0},
  "sessions_started": {"claude": 3, "codex": 5, "acp": 0, "native": 2, "ext": 0, "other": 0},
  "turns_completed":  {"claude": 21, "codex": 40, "acp": 0, "native": 9, "ext": 0, "other": 0},
  "turns_failed":     {"claude": 0, "codex": 1, "acp": 0, "native": 0, "ext": 0, "other": 0},
  "features": {"worktree_sessions": 2, "reverts": 1, "forks": 0, "remote_clients": 0},
  "errors": {"driver_crash": 0, "sync_lost": 2, "db_busy": 0}
}
```

Counts are keyed by the built-in driver kinds only. Anything else, such as a
driver kind someone added, is counted under `other`, so a custom name can
never appear. Names of custom agents, ACP commands, models from custom
providers and MCP servers are never included.

### 2.4 What it can never contain

Prompts, responses, code, diffs, file paths, project or repository names,
branch names, host names, user names, API keys, token counts, costs, custom
agent names, command lines.

This is enforced by construction, not by review:

- The report is one Rust struct in `ac-telemetry`.
- A test walks the struct's generated JSON Schema and fails if any field is a
  free-form string. Strings are allowed only as closed enums or one of three
  fixed formats: install id, date, version.
- `crates/ac-telemetry/telemetry-fields.md` is generated from the struct's doc
  comments, and a test fails when it is stale, so the public list of fields
  cannot fall behind the code.
- The collector has no access to session content. It reads counters that
  other crates increment through a narrow `Counter` enum.

### 2.5 No address logging

The telemetry client sends no headers beyond what HTTP requires. When the
receiving service is built, it must not store IP addresses; that requirement
belongs to that service's design and is recorded here so it is not forgotten.
