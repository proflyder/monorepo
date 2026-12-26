#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
CRATES="//projects/home/node/crates"
HUB="//solutions/agent-hub"
PROGRAMS=("$HUB/crates/hub-guard:hub-guard" "$HUB/adapters/t3-adapter:t3-adapter")
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

case "${1:-linux-x64}" in
  linux-x64)
    product=node-bundle
    admin=node-admin
    PROGRAMS+=("$CRATES/node-egress:node-egress" "$CRATES/node-gitcred:node-gitcred")
    suffix=-linux-x86_64
    flags=()
    ;;
  darwin-arm64)
    product=mac-node-bundle
    admin=mac-node
    suffix=""
    flags=(-c opt --platforms=//platform/bazel/zig:aarch64_macos)
    ;;
  *) echo "usage: build.sh [linux-x64|darwin-arm64]" >&2; exit 2 ;;
esac
platform="${1:-linux-x64}"
PROGRAMS+=("$CRATES/$admin:$admin")

rm -rf out
mkdir -p out/programs

"$BAZEL" build ${flags[@]+"${flags[@]}"} "${PROGRAMS[@]/%/$suffix}"
for program in "${PROGRAMS[@]}"; do
  built="$("$BAZEL" cquery ${flags[@]+"${flags[@]}"} --output=files "$program$suffix" 2>/dev/null)"
  install -m 0755 "$ROOT/$built" "out/programs/${program##*:}"
done

if [[ -z "${RELEASE_VERSION:-}" ]]; then
  echo "build: programs only; a bundle also needs RELEASE_VERSION"
  exit 0
fi

"$BAZEL" build "$CRATES/$admin:$admin"
packer="$ROOT/bazel-bin/projects/home/node/crates/$admin/$admin"
mkdir out/release
bundle="$("$packer" pack --version "$RELEASE_VERSION" --components components.json --platform "$platform" \
  --programs out/programs --output out)"
mv "$bundle" "out/release/$product.tar.gz"
cp "out/programs/$admin" "out/release/$admin"
