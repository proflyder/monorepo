#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../.. && pwd)"
PACKAGE="solutions/code-index/crates/code-index"
BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "build: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

flags=()
if [[ -n "${RELEASE_VERSION:-}" ]]; then
  flags+=("--define=code_index_version=$RELEASE_VERSION")
fi

rm -rf out
mkdir -p out

echo "== Linux x86_64, static musl =="
"$BAZEL" build ${flags[@]+"${flags[@]}"} "//$PACKAGE:code-index-linux-x86_64"
linux="$("$BAZEL" cquery ${flags[@]+"${flags[@]}"} --output=files "//$PACKAGE:code-index-linux-x86_64" 2>/dev/null)"
cp "$ROOT/$linux" out/code-index-linux-x86_64

echo "== macOS arm64 =="
"$BAZEL" build -c opt --platforms=//platform/bazel/zig:aarch64_macos ${flags[@]+"${flags[@]}"} "//$PACKAGE:code-index"
cp "$ROOT/bazel-bin/$PACKAGE/code-index" out/code-index-darwin-arm64

chmod 0755 out/code-index-*

echo "== checksums =="
if command -v sha256sum >/dev/null 2>&1; then
  (cd out && sha256sum code-index-darwin-arm64 code-index-linux-x86_64 > SHA256SUMS)
else
  (cd out && shasum -a 256 code-index-darwin-arm64 code-index-linux-x86_64 > SHA256SUMS)
fi
cat out/SHA256SUMS
ls -l out
