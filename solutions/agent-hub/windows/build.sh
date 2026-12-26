#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
HUB="solutions/agent-hub"
TESTS=(
  crates/hub-identity:attestation_tests
  crates/hub-identity:windows_file_tests
  crates/hub-guard:unit_tests
  crates/hub-guard:adapter_tests
  crates/hub-guard:chain_tests
  crates/hub-guard:control_tests
  crates/hub-guard:enrolment_tests
  crates/hub-guard:grants_tests
  crates/hub-guard:protocol_tests
  crates/hub-guard:streams_tests
  adapters/t3-adapter:unit_tests
  adapters/t3-adapter:signals_tests
  adapters/t3-adapter:tasks_tests
)
PROGRAMS=(crates/hub-guard:hub-guard adapters/t3-adapter:t3-adapter)
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

"$BAZEL" build --keep_going --platforms=//platform/bazel/windows:x86_64_windows \
  "${PROGRAMS[@]/#///$HUB/}" "${TESTS[@]/#///$HUB/}"

rm -rf out
mkdir -p out/tests
for target in "${TESTS[@]}"; do
  package="${target%%:*}"
  install -m 0755 "$ROOT/bazel-bin/$HUB/${target/://}.exe" "out/tests/${package##*/}-${target##*:}.exe"
done
for target in "${PROGRAMS[@]}"; do
  install -m 0755 "$ROOT/bazel-bin/$HUB/${target/://}.exe" out/
done
tar -czf out/tests.tar.gz -C out/tests .
rm -r out/tests
