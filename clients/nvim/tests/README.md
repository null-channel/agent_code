# Tests for agentcode.nvim

Run with `clients/nvim/scripts/test [filter]` (both suites; `AC_SUITE=unit`
or `AC_SUITE=real` for one). The runner (`run.lua`, `helpers.lua`) is a small
harness of its own: no test framework, no plugin manager, no network.

Unit and replayer suite (`tests/*_spec.lua`):

| File | Covers |
|------|--------|
| `state_spec.lua` | The reducer against every scenario in `fixtures/` (each checkpoint and final view), plus unknown events and item kinds, gaps, unknown subscribe modes |
| `format_spec.lua` | Usage formatting against `crates/ac-usage/format-vectors.json` |
| `transport_spec.lua` | `rpc.lua` and `client.lua` against the fixture replayer: a turn, a dropped connection and resubscribe, `sync.lost`, the bridge dying and restarting, paging back, timeouts, process groups |
| `render_spec.lua` | The session buffer: text against `expected/*.md`, step-by-step redraws against a fresh draw for every scenario, folds, following the end, a fast stream coalesced into few buffer updates |
| `e2e_spec.lua` | Commands, panel, prompt and requests over the replayer: approve by key, deny by command, answer and decline a question, interrupt, prompt history, Ctrl-S, selections, project add, connect, capability-driven controls |
| `review_spec.lua` | Unified diffs, completion contexts, attachments (failed send, removal), diagnostics and quickfix blocks, the statusline in every embedding, window options, the session handle, pretty JSON; reconnect rules against `fake_bridge.lua` (retry with the same key, a subscribe cut by a reconnect) |
| `docs_spec.lua` | The help file builds tags, its links resolve, every subcommand, key and event is documented |

End-to-end suite against the real binary (`tests/real/*_spec.lua`, harness in
`real/harness.lua`):

| File | Covers |
|------|--------|
| `turns_spec.lua` | A plain turn and its User events, a permission by key with the session waiting meanwhile, a question, an interrupt, two editors on one session |
| `reconnect_spec.lua` | The server killed under a connected plugin; the next prompt reconnects and the session catches up |
| `review_spec.lua` | On a git repository: quickfix, buffer reload, an unsaved buffer marked, `diff`, `diff N`, `diff --session`, `diff --disk`, `diffget`, revert with and without rewinding |
| `features_spec.lua` | `model`, `mode`, `effort`; `@` file completion and `/` commands (typed into an embedded Neovim); the usage window; `:checkhealth` |
| `sessions_spec.lua` | The picker on the server feed (live status), rename, archive, delete, fork, the startup reopen offer, telemetry |
