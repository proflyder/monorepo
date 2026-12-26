#!/usr/bin/env bash
set -euo pipefail

BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "test: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

PACKAGES=(crates/hub-guard crates/hub-identity crates/hub-testing adapters/t3-adapter)
cd "$(dirname "$0")/.."
"$BAZEL" test --keep_going \
  "${PACKAGES[@]/%/:rustfmt_windows}" \
  "${PACKAGES[@]/%/:clippy_windows}"
