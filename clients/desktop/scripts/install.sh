#!/usr/bin/env bash
# Installs the desktop app for the current user, without root, from what
# scripts/build-app.sh built:
#
#   $prefix/bin/agentcode-desktop         the app
#   $prefix/bin/agentcode                 beside it, where the app looks for it
#   $prefix/lib/agentcode/                the Claude agent's driver (driver-claude/main.mjs:
#                                         agentcode looks for <bin>/../lib/agentcode/driver-
#                                         claude/main.mjs) and its production dependencies
#                                         (the Claude Agent SDK, in node_modules) installed by
#                                         your package manager
#   ~/.local/share/applications/dev.agentcode.desktop.desktop     the launcher entry
#   ~/.local/share/icons/hicolor/<size>/apps/dev.agentcode.desktop.png
#   ~/.local/bin/agentcode-desktop        a link to the app, to start it from a terminal
#
# $prefix is ~/.local/share/agentcode-desktop (AGENTCODE_PREFIX to change; the XDG_DATA_HOME
# and HOME of the environment are honoured). Everything written is listed in
# $prefix/install-manifest.txt, which scripts/uninstall.sh removes exactly. Installing again
# replaces the previous install. Your settings, server list and sessions are not touched.
#
# The Claude Agent SDK's licence does not allow it to be bundled into something this project
# distributes, so it is installed here from the npm registry by your own package manager
# (npm, else pnpm; AGENTCODE_PM=npm|pnpm to choose), as a dependency of the driver.
# AGENTCODE_SKIP_CLAUDE=1 installs without the Claude driver. AGENTCODE_RELEASE_DIR takes the
# two executables from another directory (the tests use it).
#
# Usage: clients/desktop/scripts/install.sh

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"
release="${AGENTCODE_RELEASE_DIR:-$here/src-tauri/target/release}"
driver_src="$repo/drivers/claude"

[[ -n "${HOME:-}" ]] || { echo "install: HOME is not set" >&2; exit 1; }
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
prefix="${AGENTCODE_PREFIX:-$data_home/agentcode-desktop}"
apps="$data_home/applications"
icons="$data_home/icons/hicolor"
bin_link_dir="$HOME/.local/bin"
id="dev.agentcode.desktop"
manifest="$prefix/install-manifest.txt"

for f in "$release/agentcode-desktop" "$release/agentcode"; do
  if [[ ! -x "$f" ]]; then
    echo "install: $f is missing; run clients/desktop/scripts/build-app.sh first" >&2
    exit 1
  fi
done
skip_claude="${AGENTCODE_SKIP_CLAUDE:-0}"
if [[ "$skip_claude" != 1 && ! -f "$driver_src/dist/main.mjs" ]]; then
  echo "install: $driver_src/dist/main.mjs is missing; run scripts/build-app.sh first" >&2
  exit 1
fi

# A previous install is removed first, so nothing of it is left behind.
if [[ -f "$manifest" ]]; then
  echo "install: replacing the previous install"
  "$here/scripts/uninstall.sh" --quiet
fi

# Nothing this install writes may already be there (a previous install was removed just
# above): writing over a file of yours would make the uninstall delete it. A prefix of
# ~/.local, for example, would put the app over your own ~/.local/bin/agentcode.
targets=(
  "$prefix/bin/agentcode-desktop" "$prefix/bin/agentcode" "$prefix/uninstall.sh" "$manifest"
  "$apps/$id.desktop" "$bin_link_dir/agentcode-desktop"
)
for size in 32x32 128x128 256x256; do targets+=("$icons/$size/apps/$id.png"); done
[[ "$skip_claude" == 1 ]] || targets+=("$prefix/lib/agentcode")
if [[ "$prefix/bin" -ef "$bin_link_dir" || "$prefix/bin" == "$bin_link_dir" ]]; then
  echo "install: AGENTCODE_PREFIX/bin may not be $bin_link_dir; choose another prefix" >&2
  exit 1
fi
for t in "${targets[@]}"; do
  if [[ -e "$t" || -L "$t" ]]; then
    echo "install: $t already exists and is not from a previous install; move it away (or set AGENTCODE_PREFIX)" >&2
    exit 1
  fi
done

created=()
record() { created+=("$1 $2"); }
# Directories this install makes, outermost first, so uninstall can remove the empty ones.
make_dir() {
  local d="$1" missing=()
  while [[ ! -d "$d" ]]; do
    missing=("$d" "${missing[@]}")
    d="$(dirname "$d")"
  done
  for d in "${missing[@]}"; do
    mkdir -m 0755 "$d"
    record dir "$d"
  done
}
put() { # put <mode> <source> <target>
  make_dir "$(dirname "$3")"
  install -m "$1" "$2" "$3"
  record file "$3"
}

make_dir "$prefix"
put 0755 "$release/agentcode-desktop" "$prefix/bin/agentcode-desktop"
put 0755 "$release/agentcode" "$prefix/bin/agentcode"
# So it can be removed without the checkout.
put 0755 "$here/scripts/uninstall.sh" "$prefix/uninstall.sh"

if [[ "$skip_claude" != 1 ]]; then
  # main.mjs in driver-claude/, its dependencies one level up (lib/agentcode/node_modules),
  # where Node finds them from main.mjs and where `agentcode doctor` looks for the SDK.
  lib="$prefix/lib/agentcode"
  make_dir "$lib/driver-claude"
  record tree "$lib"
  install -m 0644 "$driver_src/dist/main.mjs" "$lib/driver-claude/main.mjs"
  sdk_version="$(node -p 'require(process.argv[1]).dependencies["@anthropic-ai/claude-agent-sdk"]' "$driver_src/package.json")"
  cat >"$lib/package.json" <<EOF
{
  "name": "agentcode-drivers",
  "private": true,
  "type": "module",
  "description": "The Claude agent's driver for agentcode (driver-claude/main.mjs), with its dependencies installed for this user",
  "license": "Apache-2.0",
  "dependencies": {
    "@anthropic-ai/claude-agent-sdk": "$sdk_version"
  }
}
EOF
  pm="${AGENTCODE_PM:-}"
  if [[ -z "$pm" ]]; then
    if command -v npm >/dev/null; then pm=npm; elif command -v pnpm >/dev/null; then pm=pnpm; fi
  fi
  echo "install: the Claude Agent SDK $sdk_version, with ${pm:-no package manager}"
  case "$pm" in
    npm) (cd "$lib" && npm install --omit=dev --no-audit --no-fund --prefer-offline) ;;
    pnpm) (cd "$lib" && pnpm install --prod --ignore-workspace --prefer-offline --config.node-linker=hoisted) ;;
    *)
      echo "install: neither npm nor pnpm was found; install the Claude Agent SDK in $lib yourself" >&2
      ;;
  esac
fi

# The launcher entry and icons.
for size in 32x32 128x128 256x256; do
  src="$here/src-tauri/icons/$size.png"
  [[ "$size" == 256x256 ]] && src="$here/src-tauri/icons/128x128@2x.png"
  put 0644 "$src" "$icons/$size/apps/$id.png"
done
make_dir "$apps"
entry="$apps/$id.desktop"
cat >"$entry" <<EOF
[Desktop Entry]
Type=Application
Version=1.5
Name=agentcode
GenericName=Coding agents
Comment=Coding agents on this computer and on your servers
Exec="$prefix/bin/agentcode-desktop"
Icon=$id
Terminal=false
Categories=Development;IDE;
Keywords=agent;coding;claude;codex;ai;
StartupNotify=true
StartupWMClass=agentcode-desktop
EOF
chmod 0644 "$entry"
record file "$entry"

make_dir "$bin_link_dir"
ln -sfn "$prefix/bin/agentcode-desktop" "$bin_link_dir/agentcode-desktop"
record link "$bin_link_dir/agentcode-desktop"

# No update-desktop-database: the entry declares no file types, and launchers watch the
# directory; its caches would be files the uninstall did not write.

{
  echo "# agentcode desktop: what scripts/install.sh put here; scripts/uninstall.sh removes it."
  echo "prefix $prefix"
  printf '%s\n' "${created[@]}"
} >"$manifest"

echo "install: done. Start it from your application launcher (agentcode), or run"
echo "  $prefix/bin/agentcode-desktop"
if ! command -v node >/dev/null; then
  echo "install: note: no node on PATH; the Claude driver needs Node 18.14 or later" >&2
fi
case ":$PATH:" in
  *":$bin_link_dir:"*) ;;
  *) echo "install: note: $bin_link_dir is not on your PATH, so 'agentcode-desktop' is not a command there" ;;
esac
echo "Uninstall with $prefix/uninstall.sh ($prefix/install-manifest.txt lists every file)."
