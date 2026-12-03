#!/usr/bin/env bash
# Removes what scripts/install.sh installed for the current user: exactly the files, links
# and directory trees listed in its manifest ($prefix/install-manifest.txt), then the
# directories it made if they are empty. It removes nothing outside the places the install
# writes to, whatever the manifest says.
#
# It does not remove your settings, server list and tokens (~/.local/share/dev.agentcode.desktop
# and the credential store), nor the server's data (~/.local/share/agentcode), and it does not
# stop a local server that is running; README.md says where those are.
#
# Usage: clients/desktop/scripts/uninstall.sh [--quiet]
#        (also installed as ~/.local/share/agentcode-desktop/uninstall.sh)

set -euo pipefail

quiet=0
[[ "${1:-}" == "--quiet" ]] && quiet=1
say() { ((quiet)) || echo "uninstall: $*"; }

[[ -n "${HOME:-}" ]] || { echo "uninstall: HOME is not set" >&2; exit 1; }
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
prefix="${AGENTCODE_PREFIX:-$data_home/agentcode-desktop}"
manifest="$prefix/install-manifest.txt"

if [[ ! -f "$manifest" ]]; then
  say "nothing to do: no install manifest at $manifest"
  exit 0
fi

# The only places an install writes to.
allowed=("$prefix" "$data_home/applications" "$data_home/icons/hicolor" "$HOME/.local/bin")
inside() {
  local p="$1" a
  [[ "$p" == /* && "$p" != *"/../"* && "$p" != *"/.." ]] || return 1
  for a in "${allowed[@]}"; do
    [[ "$p" == "$a" || "$p" == "$a/"* ]] && return 0
  done
  return 1
}
# A directory the install made on the way to one of those places (~/.local/share/icons, say),
# removed only if empty.
on_the_way() {
  local p="$1" a
  [[ "$p" == /* && "$p" != *"/../"* && "$p" != *"/.." && "$p" == "$HOME/"* ]] || return 1
  for a in "${allowed[@]}"; do
    [[ "$a" == "$p/"* ]] && return 0
  done
  return 1
}

dirs=()
while IFS= read -r line; do
  [[ -z "$line" || "$line" == "#"* ]] && continue
  kind="${line%% *}"
  path="${line#* }"
  if [[ "$kind" == prefix ]]; then
    if [[ "$path" != "$prefix" ]]; then
      echo "uninstall: the manifest is for $path, not $prefix; set AGENTCODE_PREFIX" >&2
      exit 1
    fi
    continue
  fi
  if [[ "$kind" == dir ]] && on_the_way "$path"; then
    dirs+=("$path")
    continue
  fi
  if ! inside "$path"; then
    echo "uninstall: skipping $path: not a place the install writes to" >&2
    continue
  fi
  case "$kind" in
    file) [[ -f "$path" && ! -L "$path" ]] && rm -f -- "$path" && say "removed $path" ;;
    link) [[ -L "$path" ]] && rm -f -- "$path" && say "removed $path" ;;
    tree) [[ -d "$path" && ! -L "$path" ]] && rm -rf -- "$path" && say "removed $path" ;;
    dir) dirs+=("$path") ;;
    *) echo "uninstall: skipping an unknown entry: $line" >&2 ;;
  esac
done <"$manifest"

rm -f -- "$manifest"
# Innermost first; only empty ones (rmdir refuses the others).
for ((i = ${#dirs[@]} - 1; i >= 0; i--)); do
  rmdir -- "${dirs[i]}" 2>/dev/null && say "removed ${dirs[i]}/" || true
done
say "done"
