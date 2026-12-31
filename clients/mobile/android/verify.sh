#!/usr/bin/env bash
set -euo pipefail

android_dir=$(cd -- "$(dirname -- "$0")" && pwd)
web_dir=${1:-$android_dir/../../web/build/mobile}
apk="$android_dir/build/agentcode-debug.apk"
source "$android_dir/sdk.sh"

if [[ ! -f "$apk" || ! -f "$web_dir/index.html" ]]; then
    printf 'Build the mobile web bundle and Android APK before verifying.\n' >&2
    exit 1
fi

"$tools_dir/apksigner" verify --verbose "$apk"
"$tools_dir/zipalign" -c 4 "$apk"
unzip -tq "$apk"

badging=$("$tools_dir/aapt2" dump badging "$apk")
grep -Fq "package: name='dev.agentcode.mobile'" <<< "$badging"
grep -Fxq "sdkVersion:'$min_sdk'" <<< "$badging"
grep -Fxq "targetSdkVersion:'$target_sdk'" <<< "$badging"
grep -Fq "launchable-activity: name='dev.agentcode.mobile.MainActivity'" <<< "$badging"
permissions=$("$tools_dir/aapt2" dump permissions "$apk" | sed '1d' | LC_ALL=C sort)
expected=$(printf "uses-permission: name='android.permission.%s'\n" \
    FOREGROUND_SERVICE FOREGROUND_SERVICE_SPECIAL_USE INTERNET POST_NOTIFICATIONS)
[[ "$permissions" == "$expected" ]]
manifest=$("$tools_dir/aapt2" dump xmltree "$apk" --file AndroidManifest.xml)
grep -Eq 'android:allowBackup\([^)]*\)=false$' <<< "$manifest"
grep -Eq 'android:usesCleartextTraffic\([^)]*\)=false$' <<< "$manifest"
grep -Fq 'MonitorService' <<< "$manifest"

contents=$(unzip -Z1 "$apk")
grep -Fxq classes.dex <<< "$contents"
config=$("$tools_dir/aapt2" dump xmltree "$apk" --file res/xml/network_security_config.xml)
grep -Fq 'cleartextTrafficPermitted=false' <<< "$config"
if [[ -n ${AGENTCODE_DEV_IP:-} ]]; then
    python3 "$android_dir/wifi.py" "$AGENTCODE_DEV_IP" verify "$apk" "$web_dir/index.html"
    grep -Fq "$AGENTCODE_DEV_IP" <<< "$config"
else
    ! grep -Fq 'res/raw/dev_ca' <<< "$contents" || exit 1
    cmp "$web_dir/index.html" <(unzip -p "$apk" assets/mobile/index.html)
fi
for asset in "$web_dir"/assets/*; do
    cmp "$asset" <(unzip -p "$apk" "assets/mobile/assets/${asset##*/}")
done

printf 'Verified %s\n' "$apk"
