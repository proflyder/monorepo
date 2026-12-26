#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
PACKAGE="packages/rust/windows-owner"
PROGRAMS=(owner-probe system_tests)
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

"$BAZEL" build --platforms=//platform/bazel/windows:x86_64_windows "${PROGRAMS[@]/#///$PACKAGE:}"

rm -rf out
mkdir out
for program in "${PROGRAMS[@]}"; do
  install -m 0644 "$ROOT/bazel-bin/$PACKAGE/$program.exe" out/
done
