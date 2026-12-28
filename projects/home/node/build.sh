#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
CRATES="//projects/home/node/crates"
HUB="//solutions/agent-hub"
PROGRAMS=("$HUB/crates/hub-guard:hub-guard" "$HUB/adapters/t3-adapter:t3-adapter")
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

kind=""
case "${1:-linux-x64}" in
  linux-x64)
    product=node-bundle
    admin=node-admin
    crate=node-admin
    PROGRAMS+=("$CRATES/node-egress:node-egress" "$CRATES/node-gitcred:node-gitcred")
    suffix=-linux-x86_64
    flags=()
    checks=()
    ;;
  darwin-arm64)
    product=mac-node-bundle
    admin=mac-node
    crate=owner-node
    PROGRAMS+=("$CRATES/node-launcher:node-launcher")
    suffix=""
    flags=(-c opt --platforms=//platform/bazel/zig:aarch64_macos)
    checks=(
      "$CRATES/thread-backup:unit_tests"
      //projects/home/e2e/owner-node:owner_node_tests
      //projects/home/e2e/owner-node:fake-t3
      "$HUB/crates/hub-relay:hub-relay"
    )
    ;;
  win32-x64)
    product=windows-node-bundle
    admin=windows-node.exe
    crate=owner-node
    suffix=""
    kind=.exe
    flags=(-c opt --platforms=//platform/bazel/windows:x86_64_windows)
    checks=(
      "$CRATES/node-release:unit_tests"
      "$CRATES/node-release:archive_test"
      "$CRATES/node-release:pack_test"
      "$CRATES/node-release:stage_test"
      "$CRATES/node-release:supply_test"
      "$CRATES/owner-node:unit_tests"
      //projects/home/e2e/owner-node:windows_tests
      //projects/home/e2e/owner-node:windows_t3_tests
      //projects/home/e2e/owner-node:fake-t3
      "$HUB/crates/hub-relay:hub-relay"
    )
    ;;
  *) echo "usage: build.sh [linux-x64|darwin-arm64|win32-x64]" >&2; exit 2 ;;
esac
platform="${1:-linux-x64}"
PROGRAMS+=("$CRATES/$crate:$crate")

rm -rf out
mkdir -p out/programs

place() {
  local built package="${1%:*}" name="${1##*:}"
  [[ "$name" != unit_tests ]] || name="${package##*/}-$name"
  built="$("$BAZEL" cquery ${flags[@]+"${flags[@]}"} --output=files "$1$2" 2>/dev/null)"
  install -m 0755 "$ROOT/$built" "$3/$name$kind"
}

"$BAZEL" build ${flags[@]+"${flags[@]}"} "${PROGRAMS[@]/%/$suffix}" ${checks[@]+"${checks[@]}"}
for program in "${PROGRAMS[@]}"; do
  place "$program" "$suffix" out/programs
done
if [[ "$product" == mac-node-bundle ]]; then
  mv "out/programs/$crate" "out/programs/$admin"
  launcher="$(shasum -a 256 out/programs/node-launcher | cut -d' ' -f1)"
  grep -qx "$launcher" crates/owner-node/templates/launchers.sha256 ||
    { echo "build: the launcher has new bytes, $launcher: read \"The launcher\" in MAC.md" >&2; exit 1; }
fi

if [[ -z "${RELEASE_VERSION:-}" ]]; then
  echo "build: programs only; a bundle also needs RELEASE_VERSION"
  exit 0
fi

"$BAZEL" build "$CRATES/$crate:$crate"
packer="$ROOT/bazel-bin/projects/home/node/crates/$crate/$crate"
mkdir out/release
bundle="$("$packer" pack --version "$RELEASE_VERSION" --components components.json --platform "$platform" \
  --programs out/programs --output out)"
mv "$bundle" "out/release/$product.tar.gz"
case "$product" in
  windows-node-bundle) cp "out/programs/$crate$kind" "out/release/$admin" ;;
  *) cp "out/programs/$admin" "out/release/$admin" ;;
esac
if [[ ${#checks[@]} -gt 0 ]]; then
  mkdir out/checks
  for program in "${checks[@]}"; do
    place "$program" "" out/checks
  done
  tar -czf out/release/checks.tar.gz -C out/checks .
fi
