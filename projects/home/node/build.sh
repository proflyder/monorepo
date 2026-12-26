#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
CRATES="//projects/home/node/crates"
HUB="//solutions/agent-hub"
PROGRAMS=(
  "$CRATES/node-admin:node-admin"
  "$CRATES/node-egress:node-egress"
  "$CRATES/node-gitcred:node-gitcred"
  "$HUB/crates/hub-guard:hub-guard"
  "$HUB/adapters/t3-adapter:t3-adapter"
)
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

rm -rf out
mkdir -p out/programs

"$BAZEL" build "${PROGRAMS[@]/%/-linux-x86_64}"
for program in "${PROGRAMS[@]}"; do
  built="$("$BAZEL" cquery --output=files "$program-linux-x86_64" 2>/dev/null)"
  install -m 0755 "$ROOT/$built" "out/programs/${program##*:}"
done

if [[ -z "${RELEASE_VERSION:-}" ]]; then
  echo "build: programs only; a bundle also needs RELEASE_VERSION"
  exit 0
fi

"$BAZEL" build "$CRATES/node-admin:node-admin"
packer="$ROOT/bazel-bin/projects/home/node/crates/node-admin/node-admin"
mkdir out/release
bundle="$("$packer" pack --version "$RELEASE_VERSION" --components components.json --platform linux-x64 \
  --programs out/programs --output out)"
mv "$bundle" out/release/node-bundle.tar.gz
cp out/programs/node-admin out/release/node-admin
