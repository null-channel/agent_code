#!/usr/bin/env bash
# Called from build.sh on x86-64 Linux.
set -euo pipefail
version=$1
release=$2
work=$3
out=$4
name="agentcode-$version-linux-x86_64"
prefix="$work/$name"
packages="$work/packages"
mkdir "$packages"

# One filesystem layout for the relocatable archive and all package managers.
for binary in agentcode agentcode-desktop; do
  install -Dm755 "$release/$binary" "$prefix/bin/$binary"
done
install -Dm644 LICENSE "$prefix/share/licenses/agentcode/LICENSE"
install -Dm644 scripts/release/INSTALL.md "$prefix/share/doc/agentcode/INSTALL.md"
mkdir -p "$prefix/lib"
cp -R "$work/agentcode-drivers" "$prefix/lib/agentcode"
id=dev.agentcode.desktop
install -Dm644 scripts/release/agentcode.desktop "$prefix/share/applications/$id.desktop"
for size in 32x32 128x128 256x256; do
  icon=$size
  if [[ $size == 256x256 ]]; then icon=128x128@2x; fi
  install -Dm644 "clients/desktop/src-tauri/icons/$icon.png" \
    "$prefix/share/icons/hicolor/$size/apps/$id.png"
done

tar -C "$work" --owner=0 --group=0 -czf "$packages/$name.tar.gz" "$name"
config="$PWD/scripts/release/nfpm.yaml"
(
  cd "$prefix"
  for format in deb rpm archlinux; do
    VERSION="$version" nfpm package --config "$config" --packager "$format" --target "$packages/"
  done
)

# WSLg runs the same app and local server. Keep the .deb intact.
windows="$work/windows"
mkdir "$windows"
cp "$packages"/*.deb "$windows/agentcode.deb"
cp LICENSE scripts/release/INSTALL.md "$windows/"
for cmd in scripts/release/windows/*.cmd; do
  sed 's/\r\?$/\r/' "$cmd" > "$windows/${cmd##*/}"
done
zip -jq "$packages/agentcode-$version-windows-wsl-x86_64.zip" "$windows"/*

scripts/release/verify-linux.sh "$packages" "$prefix" "$version"
mv "$packages"/* "$out/"
