#!/bin/sh
set -eu
target="$1"
identifier="$2"
identity="${BULB_SIGN_IDENTITY:-Bulb Local Code Signing}"
command -v codesign >/dev/null 2>&1 || exit 0
if security find-identity -v -p codesigning 2>/dev/null | grep -F "\"$identity\"" >/dev/null; then
  codesign --force --sign "$identity" --identifier "$identifier" --timestamp=none "$target"
else
  codesign --force --sign - --identifier "$identifier" -r="designated => identifier \"$identifier\"" "$target"
fi
