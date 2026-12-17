#!/usr/bin/env bash
# Final step of the session workflow. The editor embeds this script in the
# saved command so it also works on branches that predate the preset.
set -euo pipefail
umask 077
sid="${AGENTCODE_SESSION_ID:?missing session id}"
[[ "$sid" =~ ^ses_[A-Za-z0-9_-]{1,64}$ ]] || exit 2
share="${XDG_DATA_HOME:-$HOME/.local/share}"
# The launcher uses a quoted Exec field. Refuse special field codes and
# escape characters rather than interpreting them in a desktop file.
[[ "$share" == /* && "$share" =~ ^[a-zA-Z0-9_./\ -]+$ ]] || exit 2
base="$share/agentcode-tests/$sid"
entry="$share/applications/agentcode-test-$sid.desktop"
if [[ -e "$entry" || -L "$entry" ]]; then
  grep -Fxq "X-Agentcode-Test-Session=$sid" "$entry" || exit 2
fi
mkdir -p "$base/home" "$share/applications"
# install.sh also writes a link under HOME and desktop files under XDG_DATA_HOME.
# Give all three destinations private locations for this one installation.
HOME="$base/home" XDG_DATA_HOME="$base/data" AGENTCODE_PREFIX="$base/data/agentcode-desktop" \
  bash clients/desktop/scripts/install.sh

launcher="$(mktemp "$base/launch.XXXXXX")"
cat > "$launcher" <<'LAUNCH'
#!/usr/bin/env bash
set -euo pipefail
umask 077
base="$(cd "$(dirname "$0")" && pwd)"
export XDG_DATA_HOME="$base/data" XDG_CONFIG_HOME="$base/config"
export XDG_CACHE_HOME="$base/cache" XDG_STATE_HOME="$base/state"
# Do not let the desktop login-shell probe replace these directories.
export AGENTCODE_SHELL_ENV=0
export AGENTCODE_SOCKET="${XDG_RUNTIME_DIR:-$HOME/.cache}/agentcode-test-${base##*/}/server.sock"
bin="$XDG_DATA_HOME/agentcode-desktop/bin"
export PATH="$bin:$PATH"
if [[ "${1:-}" == --cli ]]; then
  shift
  exec "$bin/agentcode" "$@"
fi
exec "$bin/agentcode-desktop" "$@"
LAUNCH
chmod 700 "$launcher"
mv -fT "$launcher" "$base/launch"

temp="$(mktemp "$share/applications/.agentcode-test.XXXXXX")"
cat > "$temp" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Agentcode Test · ${sid: -8}
Comment=Session $sid
Exec="$base/launch"
Icon=$base/data/icons/hicolor/128x128/apps/dev.agentcode.desktop.png
Terminal=false
Categories=Development;IDE;
X-Agentcode-Test-Session=$sid
DESKTOP
mv -fT "$temp" "$entry"
