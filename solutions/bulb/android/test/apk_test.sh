#!/usr/bin/env bash
set -euo pipefail
apk="$1"
shift
entries="$(unzip -Z1 "$apk")"
[[ $# -gt 0 ]] || {
  echo "no shader files given" >&2
  exit 1
}
for entry in lib/arm64-v8a/libbulb_bridge.so "${@/#*\/assets\//assets/}"; do
  grep -qx "$entry" <<<"$entries" || {
    echo "$apk lacks $entry" >&2
    exit 1
  }
done
dex="${TEST_TMPDIR:-$(mktemp -d)}/classes.dex"
unzip -p "$apk" 'classes*.dex' >"$dex"
for class in 'Lapp/bulb/Motion;' 'Lapp/bulb/BulbLayer;'; do
  grep -aqF "$class" "$dex" || {
    echo "$apk lacks $class" >&2
    exit 1
  }
done
echo "Bulb packages into an APK"
