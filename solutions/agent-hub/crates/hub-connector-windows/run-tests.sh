#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

bazel_bin() {
  if [[ -n "${BAZELISK:-}" ]]; then
    printf '%s\n' "$BAZELISK"
    return 0
  fi
  if type -P bazel >/dev/null 2>&1; then
    type -P bazel
    return 0
  fi
  if type -P bazelisk >/dev/null 2>&1; then
    type -P bazelisk
    return 0
  fi
  echo "bazel/bazelisk not found: run \`mise install\` or set BAZELISK" >&2
  return 1
}

"$(bazel_bin)" test \
  //solutions/agent-hub/crates/hub-connector-windows:rustfmt_windows \
  //solutions/agent-hub/crates/hub-connector-windows:clippy_windows
