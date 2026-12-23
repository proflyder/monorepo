#!/usr/bin/env bash
set -euo pipefail
apk="$1"
required=(
  libbulb_bridge.so
  libjingle_peerconnection_so.so
  libwg-go.so
  libwg-quick.so
  libwg.so
)
libs="$(unzip -Z1 "$apk" | grep '^lib/' || true)"
[[ -n "$libs" ]] || {
  echo "$apk has no native libraries" >&2
  exit 1
}
abis="$(printf '%s\n' "$libs" | cut -d/ -f2 | sort -u)"
echo "APK ABIs: $(echo $abis)"
if [ "$abis" != "arm64-v8a" ]; then
  echo "expected only arm64-v8a native libraries, got: $(echo $abis)" >&2
  exit 1
fi
for name in "${required[@]}"; do
  grep -qx "lib/arm64-v8a/$name" <<<"$libs" || {
    echo "$apk lacks lib/arm64-v8a/$name" >&2
    exit 1
  }
done
