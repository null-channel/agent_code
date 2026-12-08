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
| `untrusted_spec.lua` | Server text is untrusted (security review SEC-C): crafted file names in the diff view and the quickfix list run nothing (SEC-C-1), hostile strings through every display path (session buffer, statusline, winbar, pickers, prompts, inputs, notifications, usage, telemetry, completion), `agentcode.text` |
| `approvals_spec.lua` | A permission shows exactly what will run (SEC-C-2): the whole command and edit in the card and the respond preview, long bodies folded behind a line that says so; one-line prompts and choices (SEC-C-4); turns that ended while the connection was down; undoing a CRLF diff |
| `wrap_spec.lua` | With the built-in `vim.ui.select`, a title or label padded to the screen's width cannot start a fake choice row (prompt and choices cut to one row, the cut said); server paths are not `$VAR`-expanded |
| `trust_spec.lua` | Trusting a project: the preview with hostile text in every field (escape sequences, newlines, a direction override, a name that reads like a command), nothing shortened, problems first; trust (No first, yes reads the preview again, a changed preview refused, no admin scope), untrust, project; the panel notice once and the header marker; `project.changed`; the not-trusted session message; the agent picker's origins |
| `trust_rules_spec.lua` | Trust, second round: the permission rules section with hostile text (allow first, marked; ask and deny after; unknown effects never taken for allow), the question naming allow rules, trust with the preview's digest (a conflict shows the new preview and trusts nothing; no digest falls back to reading again), why trust went by the event's reason; `agentcode.text`: each newly visible invisible character, literal markers, notifications wider than the screen |
| `machines_spec.lua` | Other computers against a stubbed server (`machines_stub.lua`): `machine/list` only when the server relays (a failure is no machines), `machine.changed` relisting and reloading a waiting session, `unavailable` read as "<name> is not connected", a session that cannot load, the computer in the session list (nothing for this one), relayed projects never the directory here, `new on=` (completion, the checkout there, a clone first with no time limit and that computer's agents, no remote, unknown or lost computer), a relayed session's changes as diff text (quickfix, `diff`, no reload, `FilesChanged`), `ask --quickfix`; and `machine/list` asked beside a recording |
| `push_spec.lua` | Push, pull request and autopush against a stubbed server: one line per outcome, the server's error and detail as given, the register, offered only where the computer can, `workspace.pushed` (a failed automatic push warned once, the header) |
| `docs_spec.lua` | The help file builds tags, its links resolve, every subcommand, key and event is documented |

End-to-end suite against the real binary (`tests/real/*_spec.lua`, harness in
`real/harness.lua`):

| File | Covers |
|------|--------|
| `turns_spec.lua` | A plain turn and its User events, a permission by key with the session waiting meanwhile, a question, an interrupt, two editors on one session |
| `reconnect_spec.lua` | The server killed under a connected plugin; the next prompt reconnects and the session catches up; a turn that ends while the bridge is down is reviewed (quickfix, User events) when it arrives in the replay |
| `review_spec.lua` | On a git repository: quickfix, buffer reload, an unsaved buffer marked, `diff`, `diff N`, `diff --session`, `diff --disk`, `diffget`, revert with and without rewinding, a CRLF file, a revert deleting files open in buffers |
| `untrusted_spec.lua` | The reviewer's crafted file name (a newline and an Ex command) through quickfix, `diff`, `diff N`, `diff --session` and the file picker; a permission whose title hides the second line of its command |
| `features_spec.lua` | `model`, `mode`, `effort`; `@` file completion and `/` commands (typed into an embedded Neovim); the usage window; `:checkhealth` |
| `sessions_spec.lua` | The picker on the server feed (live status), rename, archive, delete, fork, the startup reopen offer, telemetry |
| `trust_digest_spec.lua` | Yes passes the digest of the preview shown and nothing is read again; allow rules first in the preview and counted in the question; a file changed after the preview refused by the server (new preview shown, nothing trusted, then trusted when asked again); a scripted turn rewriting `.agentcode/config.toml` makes the server withdraw trust, and the message says why |
| `machines_spec.lua` | A second computer: two scratch servers, the second relayed through a script standing in for ssh, a local bare repository as `origin`. `new on=` cloning there then reusing the checkout, the session list, a turn there reviewed as diff text with no local buffer, `diff`; the computer lost (its ssh dies and cannot reconnect) and back, a session opened meanwhile; a project without a remote; `:checkhealth` |
| `push_spec.lua` | Push with changes (the commit on the bare remote) and with nothing, `pr` without `gh`, `autopush` on (pushed after the turn, quiet), a failed automatic push warned once, `autopush` off |
| `trust_spec.lua` | A project whose `.agentcode/` defines a mock-driver agent and an agent with a command line: the notice once and the header marker, the refused session on its agent, the preview, No, yes, `:checkhealth`, the project agent marked in the picker and running a turn; a file changed between preview and yes; trust and revocation from the command line noticed; a refused turn; untrust |
