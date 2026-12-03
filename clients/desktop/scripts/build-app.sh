#!/usr/bin/env bash
# Builds the desktop app with the agentcode binary shipped beside it:
#
#   1. the `agentcode` binary (release) from the root workspace;
#   2. copied to src-tauri/binaries/agentcode-<target triple>, where Tauri takes
#      a sidecar from (`bundle.externalBin`, given here so the plain Rust check
#      does not need the binary);
#   3. `tauri build`, which builds the page (vite) and the shell (release) and
#      puts `agentcode` beside the app's executable, where the app looks first.
#
# Extra arguments go to `tauri build`, for example `--bundles deb`, or
# `--no-bundle` for just the executables in src-tauri/target/release.
# Bundling an AppImage downloads Tauri's helper tools; the app itself makes no
# network use.
#
# Usage: clients/desktop/scripts/build-app.sh [tauri build options]
#        pnpm --filter @agentcode/desktop run build:app -- [tauri build options]

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"
triple="$(rustc -vV | sed -n 's/^host: //p')"

cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p ac-cli --bin agentcode
mkdir -p "$here/src-tauri/binaries"
cp "$repo/target/release/agentcode" "$here/src-tauri/binaries/agentcode-$triple"

cd "$here"
pnpm exec tauri build --config '{"bundle":{"externalBin":["binaries/agentcode"]}}' "$@"
