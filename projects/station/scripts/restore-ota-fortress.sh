#!/usr/bin/env bash
set -euo pipefail

IP="${STATION_IP:-192.0.2.13}"
ADB="${ADB:-adb}"
S="$IP:5555"
Q=/system/vendor/quasar

if [[ "${1:-}" != "--yes" ]]; then
  read -r -p "Restore the stock OTA/ADB files and reboot $IP? [y/N] " answer
  [[ "$answer" == "y" || "$answer" == "Y" ]] || { echo "cancelled"; exit 0; }
fi

"$ADB" connect "$S" >/dev/null 2>&1 || true
"$ADB" -s "$S" shell id 2>/dev/null | grep -q uid=0 || {
  echo "no ADB root on $S" >&2
  exit 1
}

report=$("$ADB" -s "$S" shell "
  cd $Q || exit 1
  files='activate_adb.sh device_ota_update.sh ota_script.pub launch.json onboot.sh'
  missing=
  for f in \$files; do [ -s \$f.orig ] || missing=\"\$missing \$f.orig\"; done
  if [ -n \"\$missing\" ]; then echo \"MISSING\$missing\"; exit 1; fi
  mount -o remount,rw / || exit 1
  for f in \$files; do cp -f \$f.orig \$f && cmp -s \$f.orig \$f || exit 1; done
  chmod 755 activate_adb.sh device_ota_update.sh onboot.sh
  for pid in \$(ps | grep '[r]ootkeeper.sh' | awk '{print \$1}'); do kill \$pid; done
  rm -f /data/quasar/rootkeeper.sh
  sync
  mount -o remount,ro /
  echo RESTORED
" | tr -d '\r') || true
if [[ "$report" != *RESTORED ]]; then
  echo "not restored, no reboot: ${report:-no answer from the speaker} ($Q)" >&2
  exit 1
fi
"$ADB" -s "$S" shell reboot
echo "restored + reboot sent. After boot ADB may be off; use SSH or the fake-sync to re-enable."
