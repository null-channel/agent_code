# ac-driver-codex

The agentcode driver for OpenAI Codex (driver kind `codex`). Each session
spawns its own `codex app-server` and speaks its JSON-RPC over the child's
stdin and stdout: one JSON object per line, JSON-RPC 2.0 without the
`jsonrpc` member.

## Pinned version

The protocol types in `src/wire/` are written by hand from the schema that
**Codex CLI 0.173.0** emitted with

```sh
codex app-server generate-json-schema --out <dir>
```

(stable API only, no `--experimental`). The bundled file is vendored as
`schema/codex_app_server_protocol.schemas.json`. The brief asked for 0.172.0;
0.173.0 is the version installed on the build machine, so that is the version
generated, vendored and matched here (`CODEX_SCHEMA_VERSION`).

The types read only the fields the driver uses and tolerate the rest: unknown
fields are ignored, item types and server requests this version does not know
fall back to generic handling, unknown notifications are ignored, and enums
Codex extends (statuses, efforts, plan types) are kept as strings. To move to
a newer Codex, regenerate the schema, diff it against the vendored file and
update `src/wire/` where a field the driver uses changed.

The driver uses the stable API. Resume and fork omit `excludeTurns` because
some Codex versions gate it behind `experimentalApi`. The driver ignores
the turn history returned with the thread.

## Mapping

| Ours | Codex app-server |
|------|------------------|
| open | `initialize`, `initialized`, `account/read`, `model/list`, `thread/start` |
| resume | the same handshake, then `thread/resume` with the saved thread ID |
| start turn | `turn/start` with `model`, `effort`, `approvalPolicy`, `sandboxPolicy` |
| steer | `turn/steer` with `expectedTurnId` |
| interrupt | `turn/interrupt`; the turn ends with Codex's `turn/completed` (`interrupted`) |
| fork | `thread/fork` (`lastTurnId`), then `thread/unsubscribe` for the fork; the token opens it with `thread/resume` |
| rewind | `thread/revert` (`beforeTurnId`); conversation only, files are the server's job |
| items | `item/started`, `item/completed`, `item/agentMessage/delta`, `item/plan/delta`, `item/reasoning/summaryTextDelta`, `item/reasoning/summaryPartAdded`, `item/commandExecution/outputDelta`, `item/fileChange/patchUpdated`, `item/mcpToolCall/progress`, `turn/plan/updated` |
| subagents | `subAgentActivity` and child states from `collabAgentToolCall`, grouped by thread within the parent turn |
| requests | `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`, `item/permissions/requestApproval`, `item/tool/requestUserInput`, `mcpServer/elicitation/request`; `serverRequest/resolved` withdraws a request still open |
| usage | `thread/tokenUsage/updated`, thread totals minus the total when the turn started |
| rate limits | `account/rateLimits/updated` |
| models, efforts | `model/list` (all pages, hidden models left out) |
| the model and effort a new session starts on (probe) | `config/read` (`model`, `model_reasoning_effort` of the effective configuration for the probe's directory); the catalog's `isDefault` model and its default effort when the configuration names none or Codex does not know the method |
| account | `account/read`, `account/updated` (ChatGPT sign-in is `subscription`, an API key `metered`) |
| notices | `error` with `willRetry` (retry), `model/rerouted`, `contextCompaction` items |
| session title | `thread/name/updated` for the session's thread; otherwise a title request in its own thread (below) |

The driver tracks each delegation from the parent thread's reports.
A successful spawn starts tracking. Per-child states and activity markers
supply outcomes, and reported replies appear as nested messages. A child
without a final report when the turn ends gets a cancelled tracking item
with an explanation. The driver does not open the child thread or issue a
cancellation command.

An `agentMessage` with structured `questions` also opens a linked question
card. The message stays in history. The card uses the open `liveness` value
`live_async` so older clients can treat it as a live request. The agent keeps
working, and the session shows that it needs attention. Answering steers
the current turn with the question and chosen label or free text. Dismissing
sends nothing. Unanswered cards expire when the turn ends.

Item, request and permission-mode details are in the module docs of
`src/items.rs`, `src/requests.rs` and `src/config.rs`.

Not mapped: `turn/diff/updated` (the server computes turn diffs from its
checkpoints, and file change items carry per-file diffs),
`item/fileChange/outputDelta` (deprecated), and server requests the driver
never opts into (`item/tool/call`, `account/chatgptAuthTokens/refresh`,
`attestation/generate`, the legacy `applyPatchApproval` and
`execCommandApproval`), which are answered with a JSON-RPC error.

## Permission modes

| Mode | `approvalPolicy` | sandbox |
|------|------------------|---------|
| `ask` | `untrusted` | `workspace-write` |
| `plan` | `never` | `read-only` |
| `auto` | `on-request` | `workspace-write` |
| `full_access` | `never` | `danger-full-access` |

`accept_edits` is not declared: Codex cannot allow edits while asking before
every command. A session opened with it falls back to `ask`.

## Agent settings

```toml
[agents.codex]
driver = "codex"
command = "codex"            # or ["/path/to/codex", "-c", "key=value"]
args = ["app-server"]        # default
codex_home = "~/.codex-work" # sets CODEX_HOME
env = { RUST_LOG = "warn" }
request_timeout_secs = 120
titles = true                # ask for a title for each new session
title_model = "gpt-5.4-mini" # default: the cheapest listed model
title_timeout_secs = 30
```

## Session titles

A new session opened without a title is named once (`session_title`):

- When Codex names the session's thread (`thread/name/updated`), that name
  is passed on, without usage. Whether Codex does this by itself is not
  known; nothing in its interface says it does.
- Otherwise, unless `titles = false`, the driver asks for a title beside the
  first turn, after `turn_started`, on the same app-server: `thread/start`
  with `ephemeral: true` (not saved in the Codex history), `sandbox:
  "read-only"`, `approvalPolicy: "never"`, the title instructions as
  `developerInstructions` and the chosen `model`; then one `turn/start`
  whose input is the text the person typed in the first prompt (at most
  2,000 characters) with an `outputSchema` asking for `{"title": string}`,
  and `effort` at the model's lowest. Afterwards `thread/unsubscribe`.
  This is one extra request per new session on the Codex account. Its
  usage (that thread's `thread/tokenUsage/updated`) travels with the title.
- The model is `title_model`, else the cheapest listed model by the list
  prices the server hands the driver (`CodexDriver::with_title_prices`),
  else the session's model.
- The title thread's notifications go to the request, never to the session;
  its server requests are declined. A request that fails, is refused or
  takes longer than `title_timeout_secs` (then `turn/interrupt`) gives up
  with a log line and never touches the turn. Closing the session stops it.

The first title sent wins; a resumed session or one opened with
`OpenParams.title` is never named.

Authentication is Codex's own (`codex login`). The driver never reads, copies
or forwards Codex credentials; it asks `account/read` (never with
`refreshToken`) whether Codex is signed in.

## Tests

Tests never start a real Codex and make no network calls. `tests/common/fake.rs`
is a scripted fake app-server behind the `Launcher` seam, and
`tests/transcripts/*.jsonl` are **hand-written** turn transcripts based on the
vendored schema and the app-server documentation, **not recordings** of a real
Codex. The ac-driver-api conformance suite and validator run against them.
