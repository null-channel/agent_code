#!/usr/bin/env bash
# Builds the release desktop app together with what it ships beside it:
#
#   1. the `agentcode` binary (release) from the root workspace, copied to
#      src-tauri/binaries/agentcode-<target triple>, where Tauri takes a sidecar
#      from (`bundle.externalBin`, given here so the plain Rust check does not
#      need the binary); Tauri puts it beside the app's executable, where the
#      app looks first;
#   2. the Claude agent's driver (drivers/claude/dist/main.mjs; its Claude Agent
#      SDK dependency is not bundled: scripts/install.sh installs it with your
#      package manager);
#   3. `tauri build`, which builds the page (vite) and the shell (release).
#
# Without arguments it builds the executables only (`--no-bundle`):
#   src-tauri/target/release/agentcode-desktop and .../agentcode,
# which scripts/install.sh installs for your user. Arguments go to `tauri build`
# instead, for example `--bundles deb` (see the README for the bundle formats).
#
# Needs: Rust (the toolchain in rust-toolchain.toml), Node 22 and pnpm, and the
# WebKitGTK 4.1 development files. Run `pnpm install` in the checkout first.
#
# Usage: clients/desktop/scripts/build-app.sh [tauri build options]

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"
triple="$(rustc -vV | sed -n 's/^host: //p')"

echo "build-app: agentcode (release)"
cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p ac-cli --bin agentcode
mkdir -p "$here/src-tauri/binaries"
cp "$repo/target/release/agentcode" "$here/src-tauri/binaries/agentcode-$triple"

echo "build-app: the Claude driver"
pnpm --dir "$repo" --filter @agentcode/driver-claude run build

echo "build-app: the app"
args=("$@")
if ((${#args[@]} == 0)); then
  args=(--no-bundle)
fi
cd "$here"
pnpm exec tauri build --config '{"bundle":{"externalBin":["binaries/agentcode"]}}' "${args[@]}"

echo "build-app: done:"
echo "  $here/src-tauri/target/release/agentcode-desktop"
echo "  $here/src-tauri/target/release/agentcode"
echo "  $repo/drivers/claude/dist/main.mjs"
echo "Install them for your user with clients/desktop/scripts/install.sh"
