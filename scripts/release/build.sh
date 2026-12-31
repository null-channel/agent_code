#!/usr/bin/env bash
# Build from a checkout with the frozen pnpm dependencies installed.
set -euo pipefail
umask 022
cd "$(dirname "$0")/../.."

crate_version() {
  cargo metadata --manifest-path "$1" --no-deps --locked --format-version 1 |
    node -p 'JSON.parse(require("fs").readFileSync(0)).packages.find(p => p.name === process.argv[1]).version' "$2"
}
version=$(crate_version Cargo.toml ac-cli)
desktop=$(crate_version clients/desktop/src-tauri/Cargo.toml agentcode-desktop)
tauri=$(node -p 'require("./clients/desktop/src-tauri/tauri.conf.json").version')
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || $desktop != "$version" || $tauri != "$version" ]]; then
  echo "Expected matching X.Y.Z versions for CLI ($version), desktop ($desktop) and Tauri ($tauri)" >&2
  exit 1
fi
if [[ ${GITHUB_REF_TYPE:-} == tag && $GITHUB_REF_NAME != "v$version" ]]; then
  echo "Release tag must be v$version, got $GITHUB_REF_NAME" >&2
  exit 1
fi

case "$(uname -sm)" in
  "Linux x86_64") options=(--no-bundle) ;;
  "Darwin arm64"|"Darwin x86_64") options=(--bundles app) ;;
  *) echo "Unsupported release host: $(uname -sm)" >&2; exit 1 ;;
esac
clients/desktop/scripts/build-app.sh "${options[@]}" -- --locked

release=clients/desktop/src-tauri/target/release
out="$PWD/target/packages"
mkdir -p "$out"
work=$(mktemp -d "$PWD/target/package.XXXXXXXX")
trap 'rm -rf "$work"' EXIT

# The SDK stays an npm dependency. Only ship our compiled bridge and a
# minimal manifest so users can install that dependency in a writable copy.
bridge="$work/agentcode-drivers"
mkdir -p "$bridge/driver-claude"
cp drivers/claude/dist/main.mjs "$bridge/driver-claude/"
node > "$bridge/package.json" <<'JS'
const { dependencies, license, engines } = require("./drivers/claude/package.json");
const sdk = "@anthropic-ai/claude-agent-sdk";
if (!dependencies[sdk]) throw new Error("Missing Claude SDK version");
console.log(JSON.stringify({
  name: "agentcode-driver-claude", private: true, license, engines,
  dependencies: { [sdk]: dependencies[sdk] }
}, null, 2));
JS

if [[ $(uname) == Linux ]]; then
  scripts/release/linux.sh "$version" "$release" "$work" "$out"
else
  app="$release/bundle/macos/agentcode.app"
  macos="$app/Contents/MacOS"
  executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")
  [[ $executable != agentcode && -x "$macos/$executable" ]]
  "$macos/agentcode" --version | grep -Fx "agentcode $version"
  image="$work/image"
  mkdir "$image"
  ditto "$app" "$image/agentcode.app"
  ln -s /Applications "$image/Applications"
  cp -R "$bridge" LICENSE scripts/release/INSTALL.md "$image/"
  dmg="$work/agentcode-$version-macos-$(uname -m).dmg"
  hdiutil create -volname agentcode -srcfolder "$image" -format UDZO "$dmg"
  hdiutil verify "$dmg"
  mv "$dmg" "$out/"
fi
