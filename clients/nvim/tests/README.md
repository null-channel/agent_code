# Tests for agentcode.nvim

The test runner is the owner's choice (C14 first), provided it runs in
headless Neovim (`nvim --headless`) with no network access and no plugin
manager. `state.lua` and rendering are tested against the recorded transcripts
in `fixtures/` and the fixture replayer from `crates/ac-fixtures`. See
`docs/clients.md` section 2.8.
