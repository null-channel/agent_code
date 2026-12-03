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

The driver does not opt into `experimentalApi`.

## Mapping

| Ours | Codex app-server |
|------|------------------|
| open | `initialize`, `initialized`, `account/read`, `model/list`, `thread/start` |
| resume | the same, then `thread/resume` (`excludeTurns: true`) |
| start turn | `turn/start` with `model`, `effort`, `approvalPolicy`, `sandboxPolicy` |
| steer | `turn/steer` with `expectedTurnId` |
| interrupt | `turn/interrupt`; the turn ends with Codex's `turn/completed` (`interrupted`) |
| fork | `thread/fork` (`lastTurnId`), then `thread/unsubscribe` for the fork; the token opens it with `thread/resume` |
| rewind | `thread/revert` (`beforeTurnId`); conversation only, files are the server's job |
| items | `item/started`, `item/completed`, `item/agentMessage/delta`, `item/plan/delta`, `item/reasoning/summaryTextDelta`, `item/reasoning/summaryPartAdded`, `item/commandExecution/outputDelta`, `item/fileChange/patchUpdated`, `item/mcpToolCall/progress`, `turn/plan/updated` |
| requests | `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`, `item/permissions/requestApproval`, `item/tool/requestUserInput`, `mcpServer/elicitation/request`; `serverRequest/resolved` withdraws a request still open |
| usage | `thread/tokenUsage/updated`, thread totals minus the total when the turn started |
| rate limits | `account/rateLimits/updated` |
| models, efforts | `model/list` (all pages, hidden models left out) |
| account | `account/read`, `account/updated` (ChatGPT sign-in is `subscription`, an API key `metered`) |
| notices | `error` with `willRetry` (retry), `model/rerouted`, `contextCompaction` items |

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
```

Authentication is Codex's own (`codex login`). The driver never reads, copies
or forwards Codex credentials; it asks `account/read` (never with
`refreshToken`) whether Codex is signed in.

## Tests

Tests never start a real Codex and make no network calls. `tests/common/fake.rs`
is a scripted fake app-server behind the `Launcher` seam, and
`tests/transcripts/*.jsonl` are **hand-written** turn transcripts based on the
vendored schema and the app-server documentation, **not recordings** of a real
Codex. The ac-driver-api conformance suite and validator run against them.
