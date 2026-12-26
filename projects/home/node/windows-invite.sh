#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
source "$ROOT/projects/home/node/workstation.sh"

usage() {
  cat <<'TEXT'
usage: windows-invite.sh [--settings FILE]

Prints the invitation that a new Windows node asks for. It holds a one-time token.

  --settings   JSON with relay_address, relay_key, client_relay_address, android_app;
               taken from the Linux node when not given
TEXT
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --settings) SETTINGS="${2:?--settings needs a value}"; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done

need python3
make_work_folder
read_settings
step "paste this line into the setup on the PC within 10 minutes; it works once"
"$KUBECTL" "${RELAY[@]}" token create | python3 -c '
import base64
import json
import sys

settings = json.load(open(sys.argv[1], encoding="utf-8"))
token = sys.stdin.read().strip()
if not token:
    sys.exit("windows-invite: the relay gave no token")
relay = {key: settings[key] for key in ("relay_address", "relay_key", "client_relay_address")}
if settings.get("android_app"):
    relay["android_app"] = settings["android_app"]
text = json.dumps({"relay": relay, "token": token}, separators=(",", ":"))
print("hub-invitation-1." + base64.urlsafe_b64encode(text.encode()).decode().rstrip("="))
' "$SETTINGS"
