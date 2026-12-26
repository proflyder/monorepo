#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../../.. && pwd)"
TARGETS=(
  projects/home/node/crates/node-release:unit_tests
  projects/home/node/crates/node-release:archive_test
  projects/home/node/crates/node-release:pack_test
  projects/home/node/crates/node-release:stage_test
  projects/home/node/crates/node-release:supply_test
  projects/home/node/crates/owner-node:unit_tests
  projects/home/e2e/owner-node:windows_tests
  projects/home/node/crates/owner-node:owner-node
  projects/home/e2e/owner-node:fake-t3
  solutions/agent-hub/crates/hub-guard:hub-guard
  solutions/agent-hub/adapters/t3-adapter:t3-adapter
)
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

"$BAZEL" build --keep_going --platforms=//platform/bazel/windows:x86_64_windows "${TARGETS[@]/#///}"

rm -rf out
mkdir -p out/tests out/programs
for target in "${TARGETS[@]}"; do
  package="${target%%:*}"
  name="${target##*:}"
  case "$name" in
    *_test | *_tests) into="out/tests/${package##*/}-$name.exe" ;;
    *) into="out/programs/$name.exe" ;;
  esac
  install -m 0755 "$ROOT/bazel-bin/${target/://}.exe" "$into"
done
tar -czf out/tests.tar.gz -C out tests programs
rm -r out/tests out/programs
