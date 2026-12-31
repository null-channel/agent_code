#!/usr/bin/env bash
# Compare the payload of each finished package with the original staging tree.
set -euo pipefail
packages=$1
prefix=$2
version=$3
check=$(mktemp -d "$packages/../verify.XXXXXXXX")
trap 'rm -rf "$check"' EXIT

for format in deb rpm pkg.tar.zst tar.gz; do
  root="$check/$format"
  mkdir "$root"
  case "$format" in
    deb) bsdtar -xOf "$packages"/*.deb data.tar.gz | bsdtar -xf - -C "$root" ;;
    *) bsdtar -xf "$packages"/*."$format" -C "$root" ;;
  esac
  tree="$root/usr"
  if [[ $format == tar.gz ]]; then tree="$root/${prefix##*/}"; fi
  diff -qr "$prefix" "$tree"
  test -x "$tree/bin/agentcode-desktop"
  test -s "$tree/lib/agentcode/driver-claude/main.mjs"
  test -s "$tree/lib/agentcode/package.json"
  "$tree/bin/agentcode" --version | grep -Fx "agentcode $version"
  "$tree/bin/agentcode" serve --help >/dev/null
done

bsdtar -xf "$packages"/*-windows-wsl-*.zip -C "$check"
cmp "$packages"/*.deb "$check/agentcode.deb"
for cmd in Install Desktop agentcode; do test -s "$check/$cmd.cmd"; done
