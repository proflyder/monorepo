#!/usr/bin/env bash
set -euo pipefail

BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "test: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

PACKAGES=(
  //projects/home/node/crates/node-release
  //projects/home/node/crates/node-testing
  //projects/home/node/crates/owner-node
  //projects/home/e2e/owner-node
)
cd "$(dirname "$0")"
"$BAZEL" test --keep_going \
  "${PACKAGES[@]/%/:rustfmt_windows}" \
  "${PACKAGES[@]/%/:clippy_windows}"
