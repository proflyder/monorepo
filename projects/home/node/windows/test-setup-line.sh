#!/usr/bin/env bash
set -euo pipefail

PROGRAM="${1:?usage: test-setup-line.sh PROGRAM}"
cd "$(dirname "$0")"

work="$(mktemp -d)"
python3 registry.py "$PROGRAM" > "$work/port" &
registry=$!
trap 'kill "$registry"; rm -rf "$work"' EXIT
until [[ -s "$work/port" ]]; do sleep 0.2; done
port="$(tr -d '\r\n' < "$work/port")"
bundle="$(printf 'b%.0s' {1..64})"

run_line() {
  ./setup-line.sh 0.1.2 "$1" "$bundle" pc |
    sed -e "s#https://ghcr.io#http://127.0.0.1:$port#g" -e "s/'=https'/'=http'/g" > "$work/line.txt"
  powershell -NoProfile -Command - < "$work/line.txt" 2>&1 || true
}

good="$(run_line "$(sha256sum "$PROGRAM" | cut -c1-64)")"
[[ "$good" == *"asked for setup --version 0.1.2 --bundle $bundle --node pc"* ]] || { echo "not started: $good" >&2; exit 1; }
bad="$(run_line "$(printf 'a%.0s' {1..64})")"
[[ "$bad" == *"not the program of the release"* && "$bad" != *"asked for"* ]] || { echo "started: $bad" >&2; exit 1; }
left="$(find "$(cygpath -u "$TEMP")" -maxdepth 1 -name 'agent-hub-*')"
[[ -z "$left" ]] || { echo "a folder stays: $left" >&2; exit 1; }
echo "the line starts only the program of the release"
