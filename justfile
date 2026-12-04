# agentcode task runner. The single entry point for builders and CI.
#
#   just check                 everything (what CI runs)
#   just check-crate ac-store  one Rust crate
#   just check-pkg client      one pnpm package (@agentcode/ prefix optional)
#   just fmt                   format everything
#   just build                 the release binary and the Claude driver
#
# just runs every recipe from the directory holding this file, so these work
# from any subdirectory of the repository.

set shell := ["bash", "-euo", "pipefail", "-c"]

# List the recipes.
default:
    @just --list --unsorted

# Run every check: Rust, TypeScript, Neovim, driver-name lint, generated files.
check: check-rust check-ts check-nvim lint-driver-names gen-check
    @echo "just check: all checks passed"

# Rust: format check, clippy with warnings denied, tests.
check-rust:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked

# TypeScript: install from the lockfile, then typecheck, lint and test every package.
check-ts: deps
    pnpm exec biome check package.json tsconfig.base.json biome.json
    pnpm -r run typecheck
    pnpm -r run lint
    pnpm -r run test

# Neovim plugin: StyLua format check, a headless load, and the plugin's own test suite.
check-nvim: deps
    pnpm exec stylua --config-path clients/nvim/stylua.toml --check clients/nvim scripts/nvim-smoke.lua
    nvim --headless -u NONE -l scripts/nvim-smoke.lua clients/nvim
    clients/nvim/scripts/test

# One Rust crate, for example `just check-crate ac-store`.
check-crate name:
    cargo fmt -p {{name}} -- --check
    cargo clippy -p {{name}} --all-targets --locked -- -D warnings
    cargo test -p {{name}} --locked
    scripts/lint-driver-names.sh

# One pnpm package, for example `just check-pkg client` or `just check-pkg @agentcode/client`.
check-pkg name: deps
    #!/usr/bin/env bash
    set -euo pipefail
    pkg="{{name}}"
    [[ "$pkg" == @* ]] || pkg="@agentcode/$pkg"
    pnpm --filter "$pkg" run typecheck
    pnpm --filter "$pkg" run lint
    pnpm --filter "$pkg" run test
    scripts/lint-driver-names.sh

# No branching on driver or agent names outside driver code (see the script header).
lint-driver-names:
    scripts/lint-driver-names.sh --self-test
    scripts/lint-driver-names.sh

# Format Rust, TypeScript/JSON and Lua in place.
fmt: deps
    cargo fmt --all
    pnpm exec biome format --write package.json tsconfig.base.json biome.json
    pnpm -r exec biome format --write .
    pnpm exec stylua --config-path clients/nvim/stylua.toml clients/nvim scripts/nvim-smoke.lua

# Install JavaScript dependencies exactly as locked.
deps:
    pnpm install --frozen-lockfile --silent

# `agentcode` is one program: the server (`agentcode serve`), the command-line
# client and the bridge that editors start. The crate that builds it is
# `ac-cli`; there is no separate server to install. This also builds the
# Claude driver, which the installed program finds in this checkout.
[doc('Install agentcode (server, CLI and editor bridge: one program) into ~/.cargo/bin')]
install: deps
    cargo install --locked --path crates/ac-cli
    pnpm --filter @agentcode/driver-claude run build
    @echo "installed agentcode; check it with: agentcode doctor"
    @echo "a server started by the version before keeps running until it is stopped: agentcode stop --if-older"

# The window: a desktop app around the web UI, with its own copy of
# `agentcode` beside it. Separate from `install` because building it needs the
# WebKitGTK 4.1 development files. It goes under
# ~/.local/share/agentcode-desktop with a launcher entry, and
# ~/.local/share/agentcode-desktop/uninstall.sh removes it.
[doc('Build and install the desktop app (the UI in a window) for your user')]
install-desktop: deps
    clients/desktop/scripts/build-app.sh
    clients/desktop/scripts/install.sh

# Build what a person runs: the `agentcode` binary (release) and the Claude
# driver's JavaScript, which the server starts with Node.
build: deps
    cargo build --release --locked -p ac-cli
    pnpm --filter @agentcode/driver-claude run build
    @echo "built target/release/agentcode and drivers/claude/dist/main.mjs"

# The same, unoptimised, for development and the end-to-end tests.
build-dev: deps
    cargo build --locked -p ac-cli -p ac-fixtures
    pnpm --filter @agentcode/driver-claude run build

# ---------------------------------------------------------------------------
# Code generation. F2 PLUGS IN HERE.
#
# `gen` regenerates the JSON Schema in schema/ and the TypeScript types in
# packages/protocol from the Rust types in crates/ac-protocol (F2), then the
# transcripts in fixtures/ (F5). Replace the echo with the generators, e.g.
#     cargo run -p ac-protocol --bin ac-protocol-gen -- --schema schema --ts packages/protocol/src/generated
#     cargo run -p ac-fixtures --bin ac-fixtures-gen -- --out fixtures
#
# `gen-check` is part of `just check` and CI. Replace the echo with a run of
# the same generators into a temporary directory (or with a --check flag) that
# fails when the output differs from what is committed.
# ---------------------------------------------------------------------------

# Regenerate schema/, packages/protocol types and fixtures/.
gen:
    cargo run -q --locked -p ac-protocol --bin ac-protocol-gen -- --schema schema --ts packages/protocol/src/generated
    cargo run -q --locked -p ac-fixtures --bin ac-fixtures-gen -- --out fixtures

# Fail if generated files are out of date.
gen-check:
    cargo run -q --locked -p ac-protocol --bin ac-protocol-gen -- --schema schema --ts packages/protocol/src/generated --check
    cargo run -q --locked -p ac-fixtures --bin ac-fixtures-gen -- --out fixtures --check
