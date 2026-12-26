#!/usr/bin/env bash
set -euo pipefail

DIST="${1:?usage: test-windows.sh DIRECTORY}"
DIST="$(cd "$DIST" && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"
[[ "${GITHUB_ACTIONS:-}" == "true" ]] || { echo "test: creates an account, so it runs only on a CI runner" >&2; exit 1; }

(cd "$DIST" && sha256sum -c SHA256SUMS)

WORK=/c/node-tests
OWNER_NAME="node owner"
OWNER_PASSWORD="Aa1!$(openssl rand -hex 5)"
export OWNER_NAME OWNER_PASSWORD
trap 'net user "$OWNER_NAME" //delete >/dev/null' EXIT

mkdir "$WORK"
tar -xzf "$DIST/tests.tar.gz" -C "$WORK"
cp "$HERE/run-as-owner.ps1" "$WORK"
net user "$OWNER_NAME" "$OWNER_PASSWORD" //add >/dev/null
icacls "$(cygpath -w "$WORK")" //grant "$OWNER_NAME:(OI)(CI)RX" //t //q

powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$HERE/start-as-owner.ps1")" "$(cygpath -w "$WORK")"
