#!/usr/bin/env bash
# Checks the desktop shell's Rust side: format, clippy with warnings denied,
# and the unit tests (the message bridge against an in-process fake server,
# starting the local server, the server list and token storage).
#
# It compiles the whole Tauri app against WebKitGTK 4.1 (Linux) but opens no
# window. The crate is not in the root Cargo workspace; it has its own
# Cargo.lock beside its Cargo.toml.
#
# Usage: clients/desktop/scripts/check-rust.sh      (from anywhere)
#        pnpm --filter @agentcode/desktop run check:rust

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="$here/src-tauri/Cargo.toml"

cargo fmt --manifest-path "$manifest" -- --check
cargo clippy --manifest-path "$manifest" --all-targets --locked -- -D warnings
cargo test --manifest-path "$manifest" --locked
echo "desktop Rust: all checks passed"
