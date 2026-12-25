#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
CRATES="//projects/home/node/crates"
PROGRAMS=(node-admin node-egress node-gitcred)
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

rm -rf out
mkdir -p out/programs

for program in "${PROGRAMS[@]}"; do
  target="$CRATES/$program:$program-linux-x86_64"
  "$BAZEL" build "$target"
  cp "$ROOT/$("$BAZEL" cquery --output=files "$target" 2>/dev/null)" "out/programs/$program"
done
chmod 0755 out/programs/*

if [[ -z "${HUB_GUARD:-}" || -z "${T3_ADAPTER:-}" ]]; then
  echo "build: programs only; a bundle also needs HUB_GUARD, T3_ADAPTER and RELEASE_VERSION"
  exit 0
fi
: "${RELEASE_VERSION:?a bundle needs a version}"

install -m 0755 "$HUB_GUARD" out/programs/hub-guard
install -m 0755 "$T3_ADAPTER" out/programs/t3-adapter

"$BAZEL" build "$CRATES/node-admin:node-admin"
packer="$ROOT/bazel-bin/projects/home/node/crates/node-admin/node-admin"
mkdir out/downloads
"$packer" downloads --components components.json | while read -r name url; do
  curl --fail --silent --show-error --location --proto '=https' --retry 3 \
    --output "out/downloads/$name" "$url"
done
"$packer" pack --version "$RELEASE_VERSION" --components components.json \
  --downloads out/downloads --programs out/programs --output out
rm -rf out/downloads
