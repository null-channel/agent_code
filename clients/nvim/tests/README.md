# Tests for agentcode.nvim

Run with `clients/nvim/scripts/test [filter]`. The runner (`run.lua`,
`helpers.lua`) is a small harness of its own: no test framework, no plugin
manager, no network.

| File | Covers |
|------|--------|
| `state_spec.lua` | The reducer against every scenario in `fixtures/` (each checkpoint and final view), plus unknown events and item kinds, gaps, unknown subscribe modes |
| `format_spec.lua` | Usage formatting against `crates/ac-usage/format-vectors.json` |
| `transport_spec.lua` | `rpc.lua` and `client.lua` against the fixture replayer: a turn, a dropped connection and resubscribe, `sync.lost`, the bridge dying and restarting, paging back, timeouts, process groups |
| `render_spec.lua` | The session buffer: text against `expected/*.md`, step-by-step redraws against a fresh draw for every scenario, folds, following the end, a fast stream coalesced into few buffer updates |
| `e2e_spec.lua` | Commands, panel, prompt and requests over the replayer: approve by key, deny by command, answer and decline a question, interrupt, prompt history, Ctrl-S, selections, project add, connect, capability-driven controls |
