#!/usr/bin/env bash
set -euo pipefail

BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "test: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

"$BAZEL" test \
  //packages/rust/windows-owner:rustfmt_windows \
  //packages/rust/windows-owner:clippy_windows
