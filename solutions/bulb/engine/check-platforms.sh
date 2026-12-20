#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

ROOT="$(cd ../../.. && pwd)"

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

echo "== windows-target rustfmt and clippy =="
"$BAZEL" test \
  //solutions/bulb/engine:rustfmt_windows \
  //solutions/bulb/engine:clippy_windows \
  //solutions/bulb/engine/core:rustfmt_windows \
  //solutions/bulb/engine/core:clippy_windows \
  //solutions/bulb/engine/wallpapers/bulb:rustfmt_windows \
  //solutions/bulb/engine/wallpapers/bulb:clippy_windows

echo "== macos-target clippy =="
"$BAZEL" fetch --repo=@zig_0_14_1 >/dev/null
ZIG="$("$BAZEL" info output_base)/external/+zig_sdk_repository+zig_0_14_1/zig"
[[ -x "$ZIG" ]] || { echo "check-platforms: zig not found at $ZIG" >&2; exit 1; }
export ZIG

work="$(mktemp -d "${TMPDIR:-/tmp}/bulb-macos-check.XXXXXX")"
trap 'rm -rf "$work"' EXIT
cat > "$work/zigcc" <<'WRAP'
#!/usr/bin/env bash
args=()
for a in "$@"; do
  case "$a" in
    --target=*|-mmacosx-version-min=*) ;;
    *) args+=("$a") ;;
  esac
done
exec "$ZIG" cc -target aarch64-macos "${args[@]}"
WRAP
chmod +x "$work/zigcc"

rustup target add aarch64-apple-darwin >/dev/null
cd "$ROOT"
CC_aarch64_apple_darwin="$work/zigcc" \
  CARGO_TARGET_DIR="$work/target" \
  cargo clippy --locked -p wallpaper-engine -p bulb-wallpaper -p bulb-engine --all-targets --target aarch64-apple-darwin -- -D warnings
