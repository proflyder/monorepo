#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
usage: sign-release.sh <in.apk> <out.apk>

Aligns and signs an APK with the release key and checks the signer.

Required environment:
  SIGNING_KEYSTORE              path of the keystore
  SIGNING_CERT_SHA256           expected signer certificate digest (hex)
  SIGNING_STORE_PASSWORD_FILE   file with the keystore password
                                (or SIGNING_STORE_PASSWORD)
Optional environment:
  SIGNING_KEY_PASSWORD_FILE     file with the key password (or
                                SIGNING_KEY_PASSWORD); default: the keystore password
  SIGNING_KEY_ALIAS             needed when the keystore holds several entries
  ANDROID_BUILD_TOOLS           default: $ANDROID_HOME/build-tools/36.0.0
EOF
}

die() {
  echo "sign-release: $*" >&2
  exit 1
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  usage
  exit 0
fi
if [[ $# -ne 2 ]]; then
  usage >&2
  exit 2
fi
IN_APK="$1"
OUT_APK="$2"

[[ -f "$IN_APK" ]] || die "input APK not found: $IN_APK"
[[ "$IN_APK" -ef "$OUT_APK" ]] && die "input and output APK must differ"

: "${SIGNING_KEYSTORE:?SIGNING_KEYSTORE must point at the release keystore}"
[[ -f "$SIGNING_KEYSTORE" ]] || die "keystore not found: $SIGNING_KEYSTORE"

EXPECTED_CERT="${SIGNING_CERT_SHA256:-}"
[[ -n "$EXPECTED_CERT" ]] || die "SIGNING_CERT_SHA256 must be set (fail closed)"
EXPECTED_CERT="$(printf '%s' "$EXPECTED_CERT" | tr -d ':' | tr '[:upper:]' '[:lower:]')"
[[ "$EXPECTED_CERT" =~ ^[0-9a-f]{64}$ ]] \
  || die "SIGNING_CERT_SHA256 is not a SHA-256 hex digest"

export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
BUILD_TOOLS="${ANDROID_BUILD_TOOLS:-$ANDROID_HOME/build-tools/36.0.0}"
for tool in apksigner zipalign; do
  [[ -x "$BUILD_TOOLS/$tool" ]] || die "missing $BUILD_TOOLS/$tool (set ANDROID_BUILD_TOOLS)"
done
command -v keytool >/dev/null 2>&1 || die "keytool not on PATH (install a JDK)"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sign-release.XXXXXX")"
chmod 700 "$WORK_DIR"
cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

password_file() {
  local label="$1" from_file="$2" from_env="$3" target="$4"
  local value=""
  if [[ -n "$from_file" ]]; then
    [[ -f "$from_file" ]] || die "$label password file not found: $from_file"
    value="$(cat "$from_file")"
  elif [[ -n "$from_env" ]]; then
    value="$from_env"
  else
    return 1
  fi
  [[ -n "$value" ]] || die "$label password is empty"
  (umask 077 && printf '%s' "$value" > "$target")
  return 0
}

STORE_PASS_FILE="$WORK_DIR/store.pass"
KEY_PASS_FILE="$WORK_DIR/key.pass"
password_file "keystore" "${SIGNING_STORE_PASSWORD_FILE:-}" "${SIGNING_STORE_PASSWORD:-}" \
  "$STORE_PASS_FILE" || die "set SIGNING_STORE_PASSWORD_FILE (or SIGNING_STORE_PASSWORD)"
if ! password_file "key" "${SIGNING_KEY_PASSWORD_FILE:-}" "${SIGNING_KEY_PASSWORD:-}" \
  "$KEY_PASS_FILE"; then
  cp "$STORE_PASS_FILE" "$KEY_PASS_FILE"
fi

ALIAS="${SIGNING_KEY_ALIAS:-}"
if [[ -z "$ALIAS" ]]; then
  aliases=()
  while IFS= read -r line; do
    case "$line" in
      "Alias name: "*) aliases+=("${line#Alias name: }") ;;
    esac
  done < <(keytool -list -v -keystore "$SIGNING_KEYSTORE" \
    -storepass:file "$STORE_PASS_FILE" 2>/dev/null)
  case "${#aliases[@]}" in
    0) die "keystore has no key entry (wrong password or empty keystore)" ;;
    1) ALIAS="${aliases[0]}" ;;
    *) die "keystore holds ${#aliases[@]} entries; set SIGNING_KEY_ALIAS" ;;
  esac
fi
[[ -n "$ALIAS" ]] || die "empty key alias"

ALIGNED_APK="$WORK_DIR/aligned.apk"
SIGNED_APK="$WORK_DIR/signed.apk"

echo "zipalign (16 KiB pages): $(basename "$IN_APK")"
"$BUILD_TOOLS/zipalign" -P 16 -f 4 "$IN_APK" "$ALIGNED_APK"

echo "apksigner: alias $ALIAS"
"$BUILD_TOOLS/apksigner" sign \
  --ks "$SIGNING_KEYSTORE" \
  --ks-key-alias "$ALIAS" \
  --ks-pass "file:$STORE_PASS_FILE" \
  --key-pass "file:$KEY_PASS_FILE" \
  --v1-signing-enabled false \
  --v2-signing-enabled true \
  --v3-signing-enabled true \
  --out "$SIGNED_APK" \
  "$ALIGNED_APK"

"$BUILD_TOOLS/apksigner" verify "$SIGNED_APK"

ACTUAL_CERT="$("$BUILD_TOOLS/apksigner" verify --print-certs "$SIGNED_APK" \
  | sed -n 's/^Signer #1 certificate SHA-256 digest: //p' | tr '[:upper:]' '[:lower:]')"
[[ -n "$ACTUAL_CERT" ]] || die "could not read the signer certificate"
if [[ "$ACTUAL_CERT" != "$EXPECTED_CERT" ]]; then
  die "signer is $ACTUAL_CERT, expected $EXPECTED_CERT"
fi

mkdir -p "$(dirname "$OUT_APK")"
cp "$SIGNED_APK" "$OUT_APK"
echo "signed $(basename "$OUT_APK"), signer SHA-256 $ACTUAL_CERT"
