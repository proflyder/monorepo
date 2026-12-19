#!/usr/bin/env bash
set -euo pipefail
aapt2="$1"
apk="$2"

if ! command -v "$aapt2" >/dev/null 2>&1 && [ ! -x "$aapt2" ]; then
  echo "aapt2 not found: $aapt2" >&2
  exit 1
fi

manifest="$("$aapt2" dump xmltree --file AndroidManifest.xml "$apk")"

missing=0
require() {
  if ! grep -Fq "$1" <<<"$manifest"; then
    echo "missing from packaged AndroidManifest.xml: $1" >&2
    missing=1
  fi
}

require "dev.proflyder.home.feature.call.presentation.CallActivity"
require "dev.proflyder.home.feature.call.telecom.HomeConnectionService"
require "dev.proflyder.home.feature.call.CallForegroundService"
require "android.permission.MANAGE_OWN_CALLS"
require "android.permission.FOREGROUND_SERVICE_PHONE_CALL"
require "android.permission.RECORD_AUDIO"
require "android.permission.POST_NOTIFICATIONS"
require "android.permission.ACCESS_NETWORK_STATE"
require "android.permission.MODIFY_AUDIO_SETTINGS"
require "android.permission.WAKE_LOCK"

require_attribute() {
  if ! grep -Eq ":$1\(0x[0-9a-f]+\)=(true|\(type 0x12\)0xffffffff)" <<<"$manifest"; then
    echo "packaged AndroidManifest.xml must set android:$1=true" >&2
    missing=1
  fi
}

require_attribute allowBackup
require_attribute restoreAnyVersion

if [ "$missing" -ne 0 ]; then
  echo "the call feature manifest was not merged into the APK" >&2
  exit 1
fi

echo "APK manifest carries CallActivity, both call services, the call permissions and backup with restoreAnyVersion"
