#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"
WINDOWS_PLATFORM="//platform/bazel/windows:x86_64_windows"
TARGET="//solutions/bulb/engine:bulb-engine"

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

BAZEL="$(bazel_bin)"

echo "== windows cross-build =="
"$BAZEL" build -c opt --platforms="$WINDOWS_PLATFORM" "$TARGET"
exe="$("$BAZEL" cquery -c opt --platforms="$WINDOWS_PLATFORM" --output=files "$TARGET" 2>/dev/null | grep '\.exe$' | head -n1)"
[[ -n "$exe" ]] || { echo "build-windows: no .exe output for $TARGET" >&2; exit 1; }

rm -rf out
mkdir -p out
cp "$ROOT/$exe" out/bulb-engine.exe
chmod 0644 out/bulb-engine.exe

echo "== reproducible PE =="
python3 "$ROOT/solutions/windows-logon-provider/pe_artifacts.py" normalize out/bulb-engine.exe

echo "== checksums =="
if command -v sha256sum >/dev/null 2>&1; then
  (cd out && sha256sum bulb-engine.exe > SHA256SUMS)
else
  (cd out && shasum -a 256 bulb-engine.exe > SHA256SUMS)
fi
cat out/SHA256SUMS
ls -l out/bulb-engine.exe out/SHA256SUMS
