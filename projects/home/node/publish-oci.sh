#!/usr/bin/env bash
set -euo pipefail

DEFAULT_REPOSITORY="ghcr.io/proflyder/node-bundle"
REPOSITORY="${PUBLISH_REPOSITORY:-$DEFAULT_REPOSITORY}"
PRODUCT="${REPOSITORY##*/}"
SOURCE_DIR=""
VERSION=""
REPLACE=0

die() {
  echo "publish-oci: $*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --source-dir) SOURCE_DIR="${2:?--source-dir needs a value}"; shift 2 ;;
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --replace) REPLACE=1; shift ;;
    *) die "unknown argument: $1 (usage: --source-dir DIR --version X.Y.Z [--replace])" ;;
  esac
done

case "$PRODUCT" in
  node-bundle) ADMIN=node-admin ;;
  mac-node-bundle) ADMIN=mac-node ;;
  windows-node-bundle) ADMIN=windows-node.exe ;;
  *) die "no product is published to $REPOSITORY" ;;
esac
[[ -d "$SOURCE_DIR" ]] || die "source directory not found: '$SOURCE_DIR'"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must be MAJOR.MINOR.PATCH, got '$VERSION'"
commit="${GITHUB_SHA:-}"
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || die "GITHUB_SHA must be a full commit id"
command -v oras >/dev/null 2>&1 || die "oras is required on PATH"

cd "$SOURCE_DIR"
for file in "$PRODUCT.tar.gz" "$ADMIN" SHA256SUMS; do
  [[ -f "$file" ]] || die "missing $file in $SOURCE_DIR"
done
sha256sum -c --quiet SHA256SUMS

FILES=("$PRODUCT-$VERSION.tar.gz" "$ADMIN")
mv "$PRODUCT.tar.gz" "${FILES[0]}"
sha256sum "${FILES[@]}" > SHA256SUMS

work="$(mktemp -d "${TMPDIR:-/tmp}/$PRODUCT-publish.XXXXXX")"
trap 'rm -rf "$work"' EXIT

is_published() {
  local output
  if ! output="$(oras manifest fetch "$REPOSITORY:$1" 2>&1)"; then
    grep -qiE 'not found|manifest_unknown|name unknown|name_unknown|404' <<< "$output" && return 1
    die "cannot check tag $1: $output"
  fi
  oras pull "$REPOSITORY:$1" -o "$work/$1" >/dev/null || die "tag $1 exists but cannot be pulled"
  cmp -s SHA256SUMS "$work/$1/SHA256SUMS" && return 0
  [[ "$REPLACE" -eq 1 ]] || die "tag $1 already exists with different content"
  echo "replacing $1 with the rebuilt files"
  return 1
}

if is_published "$VERSION"; then
  echo "$VERSION is already published with the same content"
else
  layers=()
  for file in "${FILES[@]}"; do
    layers+=("$file:application/octet-stream")
  done
  owner="${REPOSITORY#*/}"
  oras push "$REPOSITORY:$VERSION" \
    --artifact-type "application/vnd.${owner%%/*}.$PRODUCT.v1" \
    --annotation "org.opencontainers.image.title=$PRODUCT" \
    --annotation "org.opencontainers.image.version=$VERSION" \
    --annotation "org.opencontainers.image.revision=$commit" \
    --annotation "org.opencontainers.image.source=${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-}" \
    "${layers[@]}" "SHA256SUMS:text/plain"
fi

digest="$(oras resolve "$REPOSITORY:$VERSION")"
oras tag "$REPOSITORY@$digest" "sha-${commit:0:12}" >/dev/null

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  printf 'repository=%s\nversion=%s\ndigest=%s\n' "$REPOSITORY" "$VERSION" "$digest" >> "$GITHUB_OUTPUT"
fi
echo "published $REPOSITORY:$VERSION@$digest"
