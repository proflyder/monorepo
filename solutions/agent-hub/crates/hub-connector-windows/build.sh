#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../../.. && pwd)"
WINDOWS_PLATFORM="//platform/bazel/windows:x86_64_windows"
PACKAGE="//solutions/agent-hub/crates/hub-connector-windows"
PROGRAMS=(hub-connector hub-connector-tray)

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
"$BAZEL" build -c opt --platforms="$WINDOWS_PLATFORM" "${PROGRAMS[@]/#/$PACKAGE:}"

rm -rf out
mkdir -p out
for program in "${PROGRAMS[@]}"; do
  exe="$("$BAZEL" cquery -c opt --platforms="$WINDOWS_PLATFORM" --output=files "$PACKAGE:$program" 2>/dev/null | grep '\.exe$' | head -n1)"
  [[ -n "$exe" ]] || { echo "build: no .exe output for $program" >&2; exit 1; }
  cp "$ROOT/$exe" "out/$program.exe"
  chmod 0644 "out/$program.exe"
done

echo "== reproducible PE =="
python3 "$ROOT/solutions/windows-logon-provider/pe_artifacts.py" normalize out/*.exe

echo "== checksums =="
if command -v sha256sum >/dev/null 2>&1; then
  (cd out && sha256sum -- *.exe > SHA256SUMS)
else
  (cd out && shasum -a 256 -- *.exe > SHA256SUMS)
fi
cat out/SHA256SUMS
ls -l out
