#!/usr/bin/env bash
set -euo pipefail

DIST="${1:?usage: test-windows.sh DIRECTORY}"
DIST="$(cd "$DIST" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

(cd "$DIST" && sha256sum -c SHA256SUMS)
tar -xzf "$DIST/tests.tar.gz" -C "$WORK"

failed=()
for test in "$WORK"/*.exe; do
  name="$(basename "$test" .exe)"
  echo "::group::$name"
  timeout 180 "$test" || failed+=("$name")
  echo "::endgroup::"
done
"$DIST/hub-guard.exe" --help >/dev/null || failed+=(hub-guard)
"$DIST/t3-adapter.exe" --help >/dev/null || failed+=(t3-adapter)

[[ "${#failed[@]}" -eq 0 ]] || { echo "failed: ${failed[*]}" >&2; exit 1; }
