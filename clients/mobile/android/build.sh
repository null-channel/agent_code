#!/usr/bin/env bash
set -euo pipefail

android_dir=$(cd -- "$(dirname -- "$0")" && pwd)
web_dir=${1:-$android_dir/../../web/build/mobile}
source "$android_dir/sdk.sh"

if [[ ! -s "$web_dir/index.html" || ! -d "$web_dir/assets" ]]; then
    printf 'Mobile web bundle missing at %s. Run pnpm --filter @agentcode/web build:mobile first.\n' "$web_dir" >&2
    exit 1
fi

shopt -s nullglob
assets=("$web_dir"/assets/*)
if ((${#assets[@]} == 0)); then
    printf 'Mobile web bundle has no assets at %s.\n' "$web_dir/assets" >&2
    exit 1
fi
for asset in "${assets[@]}"; do
    if [[ ! -f "$asset" || -L "$asset" || ! ${asset##*/} =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
        printf 'Expected a regular file with an Android-compatible asset name at %s.\n' "$asset" >&2
        exit 1
    fi
done

build_dir="$android_dir/build"
mkdir -p "$build_dir"
work_dir=$(mktemp -d "$build_dir/apk.XXXXXXXX")
trap 'rm -rf -- "$work_dir"' EXIT
mkdir -p "$work_dir/assets/mobile/assets" "$work_dir/generated" "$work_dir/classes" "$work_dir/dex"
cp "$web_dir/index.html" "$work_dir/assets/mobile/"
cp "${assets[@]}" "$work_dir/assets/mobile/assets/"

cp -R "$android_dir/res" "$work_dir/res"
if [[ -n ${AGENTCODE_DEV_IP:-} ]]; then
    python3 "$android_dir/wifi.py" "$AGENTCODE_DEV_IP" bundle "$work_dir"
fi
"$tools_dir/aapt2" compile --dir "$work_dir/res" -o "$work_dir/resources.zip"
"$tools_dir/aapt2" link --manifest "$android_dir/AndroidManifest.xml" -I "$android_jar" \
    --debug-mode --min-sdk-version "$min_sdk" --target-sdk-version "$target_sdk" \
    --java "$work_dir/generated" -A "$work_dir/assets" -o "$work_dir/unsigned.apk" "$work_dir/resources.zip"

java_bin=${JAVA_HOME:+$JAVA_HOME/bin/}
"${java_bin}javac" --release 17 -Xlint:all -Werror -cp "$android_jar" -d "$work_dir/classes" \
    "$android_dir"/src/dev/agentcode/mobile/*.java "$work_dir/generated/dev/agentcode/mobile/R.java"
"${java_bin}jar" --create --file "$work_dir/classes.jar" -C "$work_dir/classes" .
"$tools_dir/d8" --lib "$android_jar" --min-api "$min_sdk" --output "$work_dir/dex" "$work_dir/classes.jar"
zip -q -j "$work_dir/unsigned.apk" "$work_dir/dex/classes.dex"
"$tools_dir/zipalign" -f 4 "$work_dir/unsigned.apk" "$work_dir/aligned.apk"

# Reuse the standard Android debug key across worktrees when available.
debug_keystore="${ANDROID_USER_HOME:-$HOME/.android}/debug.keystore"
if [[ ! -f "$debug_keystore" ]]; then debug_keystore="$build_dir/debug.keystore"; fi
if [[ ! -f "$debug_keystore" ]]; then
    "${java_bin}keytool" -genkeypair -keystore "$work_dir/debug.keystore" -storetype PKCS12 \
        -storepass android -keypass android -alias androiddebugkey -dname 'CN=Android Debug,O=Android,C=US' \
        -keyalg RSA -keysize 2048 -validity 10000
    ln "$work_dir/debug.keystore" "$debug_keystore" 2>/dev/null || [[ -f "$debug_keystore" ]]
fi
"$tools_dir/apksigner" sign --ks "$debug_keystore" --ks-key-alias androiddebugkey \
    --ks-pass pass:android --key-pass pass:android --v4-signing-enabled false \
    --out "$work_dir/signed.apk" "$work_dir/aligned.apk"

apk="$build_dir/agentcode-debug.apk"
mv -f "$work_dir/signed.apk" "$apk"
printf '%s\n' "$apk"
