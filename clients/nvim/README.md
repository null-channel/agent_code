# agentcode.nvim

Neovim client for the agentcode server. Lua, Neovim 0.11 or newer, developed
against 0.12. No required dependencies.

- Owners: work package **C14** (rpc, state, session and prompt buffers) in
  phase 1, then **A4** (requests, review, pickers, usage, statusline, health)
  in phase 2. See `docs/build-plan.md` and `AGENTS.md`.
- Governed by: `docs/clients.md` section 2.
- Status: placeholder created by F1. `require("agentcode").setup()` exists and
  does nothing.

Layout (from `docs/clients.md` section 2.1): `lua/agentcode/` for modules,
`plugin/agentcode.lua` for commands, `tests/` for the headless test suite.
Formatting follows `stylua.toml`.

Check this plugin with `just check-nvim`. It currently loads the plugin in
headless Neovim and calls `setup()`. When C14 adds a test runner, wire it into
the `check-nvim` recipe in the root `justfile` (ask the lead, F1 owns it) or
report the command to run.
