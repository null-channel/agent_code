#!/usr/bin/env bash
# The end-to-end walk (e2e/walk.ts): builds the agentcode binary and the app (debug, the
# page built into it), then drives the app on a virtual display against a real local server
# with the mock agent. Nothing of yours is touched: the walk runs in a temporary sandbox
# (its own XDG directories, HOME, session bus and display) and stops everything it started.
#
# Needs: Xvfb, WebKitWebDriver (webkit2gtk-4.1's WebDriver), dbus-daemon, ImageMagick's
# `import`, git, Node 22.18 or later; python3 with PyGObject and GTK 3 for the notification
# step (skipped without them).
#
# Usage: clients/desktop/scripts/e2e.sh [--no-build] [app executable]
#        pnpm --filter @agentcode/desktop run e2e
# Screenshots and logs go to clients/desktop/e2e/output (AGENTCODE_E2E_OUT to change).

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"

build=1
if [[ "${1:-}" == "--no-build" ]]; then
  build=0
  shift
fi

missing=()
for tool in Xvfb WebKitWebDriver dbus-daemon import git node; do
  command -v "$tool" >/dev/null || missing+=("$tool")
done
if ((${#missing[@]})); then
  echo "e2e: missing ${missing[*]}" >&2
  exit 2
fi

if ((build)); then
  cargo build --locked --manifest-path "$repo/Cargo.toml" -p ac-cli --bin agentcode
  (cd "$here" && pnpm exec tauri build --debug --no-bundle)
fi

app="${1:-$here/src-tauri/target/debug/agentcode-desktop}"
bin_dir="${AGENTCODE_BIN_DIR:-$repo/target/debug}"
if [[ ! -x "$bin_dir/agentcode" ]]; then
  echo "e2e: no agentcode in $bin_dir (set AGENTCODE_BIN_DIR)" >&2
  exit 2
fi

out="${AGENTCODE_E2E_OUT:-$here/e2e/output}"
rm -rf "$out"
AGENTCODE_BIN_DIR="$bin_dir" AGENTCODE_E2E_OUT="$out" node "$here/e2e/walk.ts" "$app"
