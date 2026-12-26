#!/usr/bin/env bash
set -euo pipefail

DIST="${1:?usage: test-windows.sh DIRECTORY}"
DIST="$(cd "$DIST" && pwd)"
[[ "${GITHUB_ACTIONS:-}" == "true" ]] || { echo "test: creates an account, so it runs only on a CI runner" >&2; exit 1; }

(cd "$DIST" && sha256sum -c SHA256SUMS)

OTHER_USER_NAME=other-user
OTHER_USER_PASSWORD="Aa1!$(openssl rand -hex 5)"
OWNER_PROBE_BIN="$(cygpath -w "$DIST/owner-probe.exe")"
export OTHER_USER_NAME OTHER_USER_PASSWORD OWNER_PROBE_BIN

trap 'net user "$OTHER_USER_NAME" //delete >/dev/null' EXIT
net user "$OTHER_USER_NAME" "$OTHER_USER_PASSWORD" //add >/dev/null

"$DIST/system_tests.exe" --test-threads=4
