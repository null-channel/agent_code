#!/usr/bin/env bash
# Pass a file holding the selected phone's ro.serialno. A wireless endpoint can
# change on every connection, so check identity on the transport used to install.
set -euo pipefail

if [[ $# != 1 || ! -s $1 ]]; then
    echo "Usage: $0 PATH_TO_PHONE_SERIAL_FILE" >&2
    exit 2
fi
serial=$(<"$1")
if [[ ! $serial =~ ^[[:alnum:]_.-]+$ || $serial == unknown ]]; then
    echo "Invalid phone selection." >&2
    exit 2
fi

android_dir=$(cd -- "$(dirname -- "$0")" && pwd)
"$android_dir/verify.sh"
source "$android_dir/sdk.sh"
adb="$sdk_dir/platform-tools/adb"
devices=$("$adb" devices -l)
while read -r name state details; do
    [[ $state == device && $details =~ transport_id:([0-9]+) ]] || continue
    transport=${BASH_REMATCH[1]}
    [[ $name == *:* || $name == adb-"$serial"-* || $name == "$serial" ]] || continue
    actual=$("$adb" -t "$transport" shell -n getprop ro.serialno) || continue
    [[ $actual == "$serial" ]] || continue
    "$adb" -t "$transport" install -r "$android_dir/build/agentcode-debug.apk" </dev/null
    installed=$("$adb" -t "$transport" shell -n pm path dev.agentcode.mobile)
    [[ $installed == package:* ]] || { echo "Could not verify installation." >&2; exit 1; }
    echo "Verified Agentcode on the selected phone."
    exit 0
done <<< "$devices"

echo "Selected phone offline. Reconnect USB or Wireless debugging, then retry. APK retained." >&2
exit 1
