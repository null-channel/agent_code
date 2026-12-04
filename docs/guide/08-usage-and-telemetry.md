# 8. Usage numbers and telemetry

These are two separate things:

| | Usage | Telemetry |
|---|-------|-----------|
| What | What your agents consumed and produced | Counts of how the software is used |
| For whom | You | The project's maintainers |
| Where it lives | Your server's database; it never leaves the server | Sent to the project, if you turn it on |
| Default | Always recorded | Off |

## Usage

The server records one row per turn: what the turn used and what it changed.
Every total you see anywhere is a sum over these rows, and you can always see
the rows behind a total.

### The numbers

| Number | Meaning |
|--------|---------|
| **Turns** | How many prompts were answered. |
| **In / Out** | Tokens the model read and wrote, in the model's own units. |
| **Cache read** | Input tokens served from the provider's prompt cache, counted apart because they are billed differently. |
| **Cost** | What the turns cost in US dollars, with a label saying where the figure came from (below). |
| **Billing** | How the agent is paid for: `metered` (per token, an API key), `subscription` (included in a plan), `unknown`, or `mixed` in a total whose turns differ. |
| **Working / Waiting** | Time the agent spent working, and time it spent waiting for you to answer a request. |
| **Tool calls** | How many actions the agent took (commands, edits, reads, searches). |
| **Files / Lines** | Files changed, and lines added and removed, measured between the checkpoints before and after each turn. |
| **Context** | How full the model's context window is, as a share of its size (shown per turn and live in Neovim). |

A number the agent does not report is shown as a dash (`—`), never as zero.
How much each agent reports differs: `agentcode --json agents` shows each
agent's `usage` and `cost` capabilities. Codex, Claude and the native driver
report tokens; most ACP agents report only how full the context is.

Three things in a total are not plain sums:

- **Context** is the latest value, not a sum.
- **Files** counts a file once for each turn that touched it.
- **Billing** is the rows' common value, or `mixed` when they differ.

A turn undone by a revert stays counted: its tokens were spent. Model calls
the native agent makes in the background (titles, summarising old turns) are
rows of their own, marked with their purpose, so they are counted rather than
hidden.

### Cost labels

| Label | Meaning | Shown as |
|-------|---------|----------|
| reported | The agent or the provider gave the figure. | `$0.0421` |
| estimated | Tokens multiplied by the list prices in the model catalog. Not an exact charge. | `about $0.0421` |
| included in subscription | The agent runs on a subscription; the figure is what the tokens would cost at API prices. | `about $0.0421`, with a note; in full, `about $0.0421 at API prices (included in subscription)` |
| not available | No cost and not enough tokens to estimate one. | `—` |

Tables end with notes that explain the wording used in them, for example:

```
about: estimated from list prices in the model catalog; not an exact charge.
subscription: included in subscription; the cost is about what it would be at API prices.
—: not reported.
```

The model catalog is built into the program. `agentcode models refresh URL`
replaces it with one you download, from the next server start
([chapter 3](03-cli.md)).

### `agentcode usage`

```sh
agentcode usage --since 7d --by agent
```

```
Agent  Turns   In  Out  Cache read    Cost  Billing  Working  Waiting  Tool calls  Files  Lines
mock       8  600  150         300  $0.006  —             1s      <1s           3      0  +0 -0
-----------------------------------------------------------------------------------------------
Total      8  600  150         300  $0.006  —             1s      <1s           3      0  +0 -0

Files changed counts a file once for each turn that touched it.
—: not reported.
```

- `--by` groups by `day` (the default), `agent`, `model`, `project` or
  `session`.
- `--since` and `--until` take an age (`30m`, `24h`, `7d`, `2w`), a date
  (`2026-11-01`) or an RFC 3339 time. Without `--since`, all turns count.
- Days are grouped in the server's local time zone, or the one
  `[server] usage_time_zone` sets ([chapter 4](04-configuration.md)).
- `--json` prints the totals as JSON.

In Neovim, `:AgentCode usage` shows the current session's numbers and the
same totals; `<CR>` on a total lists the turns behind it.

### Export

```sh
agentcode usage export                              # CSV on standard output
agentcode usage --since 30d export --format json -o usage.json
```

`export` writes the per-turn rows. The period options go before `export`.
`-o FILE` writes the file with mode 0600 and says how many rows it wrote. The
CSV columns are:

```
turn_id,session_id,project_id,agent_id,driver,model,purpose,started_at,
tokens_input,tokens_output,tokens_cache_read,tokens_cache_write,tokens_reasoning,
cost_amount,cost_currency,cost_source,billing,
duration_total_ms,duration_working_ms,duration_waiting_ms,
tool_calls,files_changed,lines_added,lines_removed,context_used,context_size,models
```

(one line in the file). An empty field means not reported. `cost_source` is
`reported` or `estimated`. The JSON form is an array of the same rows, with
the numbers grouped in a `usage` object.

### Deleting sessions

Deleting a session deletes its usage rows too, so totals shrink. To keep the
rows, set `keep_after_delete = true` in `[usage]`
([chapter 4](04-configuration.md)).

## Telemetry

Telemetry is **off** unless you turn it on. While it is off, nothing is
counted and nothing is sent. Only the server can send it; the clients contain
no analytics, crash reporting or tracking of any kind.

When it is on, the server sends at most one small report a day: counts for the
previous day, as one JSON document. A day with nothing counted sends nothing.

### Seeing what would be sent

```sh
agentcode telemetry preview
```

prints exactly the report that would be sent, for the counts so far:

```json
{
  "schema": 1,
  "install_id": "6200bbd4-0347-46fe-86bb-e73914567455",
  "day": "2026-12-03",
  "version": "0.1.0",
  "os": "linux",
  "arch": "x86_64",
  "clients": { "editor": 0, "desktop": 0, "web": 0, "cli": 0, "other": 0 },
  "sessions_started": { "claude": 0, "codex": 0, "acp": 0, "native": 0, "ext": 0, "other": 0 },
  "turns_completed": { "claude": 0, "codex": 0, "acp": 0, "native": 0, "ext": 0, "other": 0 },
  "turns_failed": { "claude": 0, "codex": 0, "acp": 0, "native": 0, "ext": 0, "other": 0 },
  "features": { "worktree_sessions": 0, "reverts": 0, "forks": 0, "remote_clients": 0 },
  "errors": { "driver_crash": 0, "sync_lost": 0, "db_busy": 0 }
}
```

(The command prints it with one value per line.) That is every field there
is. The install id is random, derived from nothing, and
`agentcode telemetry reset-id` replaces it. Counts are kept only for the
built-in driver kinds; anything else counts as `other`, so a name you chose
never appears. A report never contains prompts, answers, code, diffs, file
paths, project, branch, host or user names, keys, token counts, costs, agent
names or command lines. The fields are listed in
[`crates/ac-telemetry/telemetry-fields.md`](../../crates/ac-telemetry/telemetry-fields.md).

`agentcode telemetry log` prints every report this server has sent, with the
time it was sent.

### Turning it on and off

```sh
agentcode telemetry status
```

```
Telemetry    off
Why          off by default
Endpoint     none
Last report  never
```

| Command | Does |
|---------|------|
| `agentcode telemetry enable` | turns it on |
| `agentcode telemetry disable` | turns it off |
| `agentcode setup` | asks once whether to turn it on, with No as the default; never asks again |
| `:AgentCode telemetry on` / `off` | the same from Neovim, after asking you |

Both print the new status. `Why` explains the state, for example:

```
off by default
on: enabled in settings
off: turned off in settings
on, but no endpoint is configured, so nothing is sent
forced off by DO_NOT_TRACK
forced off by AGENTCODE_TELEMETRY=off
```

The endpoint is set when the program is built and can be overridden or
emptied with `[server] telemetry_endpoint` ([chapter 4](04-configuration.md));
`""` means reports are never sent. A build without an endpoint shows
`Endpoint  none` and sends nothing even when telemetry is on; `preview` still
works.

### Environment overrides

Two environment variables force telemetry off, whatever the setting says.
They are read by the server when it starts, so set them in the environment
the server starts from. The systemd unit that `agentcode service install`
writes copies only `PATH`; add others to the unit yourself, for example with
`systemctl --user edit agentcode`.

| Variable | Forces telemetry off when set to |
|----------|----------------------------------|
| `DO_NOT_TRACK` | anything except empty, `0` or `false` |
| `AGENTCODE_TELEMETRY` | `off`, `0`, `false` or `no` (in any case) |
