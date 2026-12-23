#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
DEFAULT_REPOSITORY="ghcr.io/proflyder/pulsar-firmware"
DEFAULT_SOURCE="https://github.com/proflyder/monorepo"
REPOSITORY="${OCI_REPOSITORY:-$DEFAULT_REPOSITORY}"
SOURCE_URL="${OCI_SOURCE_URL:-$DEFAULT_SOURCE}"
VERSION_FILE="${VERSION_FILE:-$HERE/VERSION}"
SOURCE_DIR=""
VERSION_OVERRIDE=""
REPLACE=0
OUTPUT_SUMMARY="${GITHUB_STEP_SUMMARY:-}"

usage() {
  echo "usage: $0 --source-dir DIR [--repository REPOSITORY] [--version VERSION] [--replace]" >&2
}

die() {
  echo "publish-oci: $*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --source-dir)
      SOURCE_DIR="${2:?--source-dir needs a value}"
      shift 2
      ;;
    --repository)
      REPOSITORY="${2:?--repository needs a value}"
      shift 2
      ;;
    --version)
      VERSION_OVERRIDE="${2:?--version needs a value}"
      shift 2
      ;;
    --replace)
      REPLACE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage
      die "unknown argument: $1"
      ;;
  esac
done

[[ -n "$SOURCE_DIR" ]] || { usage; die "--source-dir is required"; }
[[ -d "$SOURCE_DIR" ]] || die "source directory not found: $SOURCE_DIR"
command -v oras >/dev/null 2>&1 || die "oras CLI is required on PATH"

version="${VERSION_OVERRIDE:-$(tr -d '[:space:]' < "$VERSION_FILE")}"
[[ "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
  die "version must be vMAJOR.MINOR.PATCH, got '$version'"

file_path() {
  local name="$1"
  if [[ -f "$SOURCE_DIR/$name" ]]; then
    printf '%s\n' "$SOURCE_DIR/$name"
  elif [[ -f "$SOURCE_DIR/pulsar/$name" ]]; then
    printf '%s\n' "$SOURCE_DIR/pulsar/$name"
  else
    die "missing $name in $SOURCE_DIR"
  fi
}

files=(
  "$(file_path pulsar-aarch64.bin)"
  "$(file_path pulsar-armhf.bin)"
  "$(file_path SHA256SUMS)"
  "$(file_path zigbee-coordinator.ybl)"
  "$(file_path zigbee-router.ybl)"
)
stage="$(dirname "${files[0]}")"

(
  cd "$stage"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -c --quiet SHA256SUMS
  else
    shasum -a 256 -c --quiet SHA256SUMS
  fi
)

push_artifact() {
  local destination="$1"
  (
    cd "$stage"
    oras push "$destination" \
      --artifact-type "application/vnd.proflyder.pulsar.release.v1" \
      --annotation "org.opencontainers.image.version=$version" \
      --annotation "org.opencontainers.image.source=$SOURCE_URL" \
      pulsar-aarch64.bin pulsar-armhf.bin SHA256SUMS \
      zigbee-coordinator.ybl zigbee-router.ybl
  )
}

same_content() {
  local tmp result=0
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/pulsar-published.XXXXXX")"
  if ! oras pull "$REPOSITORY:$version" -o "$tmp" >/dev/null 2>&1; then
    rm -rf "$tmp"
    die "$REPOSITORY:$version exists but cannot be pulled; refusing to overwrite it"
  fi
  cmp -s "$stage/SHA256SUMS" "$tmp/SHA256SUMS" || result=1
  rm -rf "$tmp"
  return "$result"
}

if [[ "$REPLACE" -eq 1 ]]; then
  push_artifact "$REPOSITORY:$version"
elif output="$(oras manifest fetch "$REPOSITORY:$version" 2>&1)"; then
  same_content || die "$REPOSITORY:$version already exists with different content; the computed version must increase"
  echo "$REPOSITORY:$version is already published with identical content; not pushing it again"
elif grep -qiE 'not found|manifest_unknown|name unknown|404' <<< "$output"; then
  push_artifact "$REPOSITORY:$version"
else
  die "cannot check $REPOSITORY:$version: $output"
fi
digest="$(oras resolve "$REPOSITORY:$version")"
oras tag "$REPOSITORY:$version" latest >/dev/null

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  {
    echo "repository=$REPOSITORY"
    echo "version=$version"
    echo "digest=$digest"
  } >> "$GITHUB_OUTPUT"
fi

printf 'published %s:%s\ndigest: %s\n' "$REPOSITORY" "$version" "$digest"
if [[ -n "$OUTPUT_SUMMARY" ]]; then
  {
    echo "### publish-native / pulsar"
    echo
    echo "- repository: \`$REPOSITORY\`"
    echo "- tags: \`$version, latest\`"
    echo "- artifact: \`$REPOSITORY@$digest\`"
    echo "- layers: \`pulsar-aarch64.bin\`, \`pulsar-armhf.bin\`, \`SHA256SUMS\`, \`zigbee-*.ybl\`"
  } >> "$OUTPUT_SUMMARY"
fi
