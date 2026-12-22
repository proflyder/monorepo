#!/usr/bin/env bash
set -euo pipefail

REGISTRY="${CODE_INDEX_REGISTRY:-https://ghcr.io}"
PACKAGE="ghcr.io/proflyder/code-index"
REPOSITORY="${PACKAGE#*/}"
DATA="${CODE_INDEX_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/code-index}"
VERSIONS="$DATA/versions"
LINK="$HOME/.local/bin/code-index"
WORK=""

usage() {
  cat <<'TEXT'
usage: install.sh install [version]     the newest version when none is given
       install.sh rollback              back to the version before the last install
       install.sh uninstall [--purge]   --purge also deletes the project list and all indexes
TEXT
}

die() {
  echo "install.sh: $*" >&2
  exit 1
}

cleanup() {
  [[ -z "$WORK" ]] || rm -rf "$WORK"
}
trap cleanup EXIT

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum < "$1" | cut -d' ' -f1
  else
    shasum -a 256 < "$1" | cut -d' ' -f1
  fi
}

file_for_this_machine() {
  case "$(uname -sm)" in
    "Darwin arm64") echo code-index-darwin-arm64 ;;
    "Linux x86_64") echo code-index-linux-x86_64 ;;
    *) die "no build for $(uname -sm); there are macOS arm64 and Linux x86_64" ;;
  esac
}

fetch() {
  curl -fsSL --connect-timeout 15 -H "Authorization: Bearer $TOKEN" "$@"
}

log_in() {
  TOKEN="$(curl -fsSL --connect-timeout 15 "$REGISTRY/token?service=ghcr.io&scope=repository:$REPOSITORY:pull" |
    sed -n 's/.*"token" *: *"\([^"]*\)".*/\1/p')" || die "cannot reach $REGISTRY"
  [[ -n "$TOKEN" ]] || die "$REGISTRY gave no anonymous token; is the package public?"
}

newest_version() {
  fetch "$REGISTRY/v2/$REPOSITORY/tags/list?n=10000" | tr ',[]' '\n\n\n' |
    sed -n 's/^ *"\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)".*$/\1/p' |
    sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1
}

digest_of_tag() {
  fetch -I -H "Accept: application/vnd.oci.image.manifest.v1+json" "$REGISTRY/v2/$REPOSITORY/manifests/$1" |
    tr -d '\r' | awk 'tolower($1) == "docker-content-digest:" { print $2 }' | tail -n 1
}

layer_digest() {
  tr -d '\n\r\t ' < "$1" | awk -v title="\"org.opencontainers.image.title\":\"$2\"" '{
    count = split($0, layers, /"mediaType"/)
    for (i = 1; i <= count; i++)
      if (index(layers[i], title) && match(layers[i], /sha256:[0-9a-f]+/))
        print substr(layers[i], RSTART, RLENGTH)
  }' | head -n 1
}

download() {
  local kind="$1" digest="$2" target="$3"
  [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || die "the registry returned no digest for $(basename "$target")"
  fetch -H "Accept: application/vnd.oci.image.manifest.v1+json" -o "$target" \
    "$REGISTRY/v2/$REPOSITORY/$kind/$digest" || die "download of $digest failed, nothing was changed"
  [[ "sha256:$(sha256 "$target")" == "$digest" ]] || die "$digest does not match its content, nothing was changed"
}

current_version() {
  local target
  [[ -L "$LINK" ]] || return 0
  target="$(readlink "$LINK")"
  case "$target" in
    "$VERSIONS"/*/code-index) basename "$(dirname "$target")" ;;
  esac
}

refuse_foreign_link() {
  if [[ -e "$LINK" || -L "$LINK" ]] && [[ -z "$(current_version)" ]]; then
    die "$LINK was not made by this script; move it away first"
  fi
}

switch_to() {
  mkdir -p "$(dirname "$LINK")"
  ln -s "$VERSIONS/$1/code-index" "$LINK.new.$$"
  mv -f "$LINK.new.$$" "$LINK"
}

remember_previous() {
  echo "$1" > "$VERSIONS/previous.$$"
  mv -f "$VERSIONS/previous.$$" "$VERSIONS/previous"
}

previous_version() {
  if [[ -f "$VERSIONS/previous" ]]; then
    cat "$VERSIONS/previous"
  fi
}

install_version() {
  local version="$1" file current digest binary directory name
  file="$(file_for_this_machine)"
  refuse_foreign_link
  log_in
  if [[ -z "$version" ]]; then
    version="$(newest_version)" || die "cannot list the published versions"
    [[ -n "$version" ]] || die "no version is published"
  fi
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like 0.2.7, got '$version'"
  current="$(current_version)"

  mkdir -p "$(dirname "$DATA")"
  [[ -d "$DATA" ]] || mkdir -m 0700 "$DATA"
  mkdir -p "$VERSIONS"
  WORK="$(mktemp -d "$VERSIONS/.download.XXXXXX")"

  digest="$(digest_of_tag "$version")" || die "version $version is not published"
  download manifests "$digest" "$WORK/manifest"
  binary="$(layer_digest "$WORK/manifest" "$file")"
  directory="$VERSIONS/$version"
  if [[ ! -f "$directory/code-index" || "sha256:$(sha256 "$directory/code-index")" != "$binary" ]]; then
    download blobs "$binary" "$WORK/code-index"
    chmod 0755 "$WORK/code-index"
    "$WORK/code-index" --version >/dev/null || die "$version does not start on this machine, nothing was changed"
    mkdir -p "$directory"
    mv -f "$WORK/code-index" "$directory/code-index"
  fi

  if [[ -n "$current" && "$current" != "$version" ]]; then
    remember_previous "$current"
  fi
  switch_to "$version"
  for directory in "$VERSIONS"/*/; do
    name="$(basename "$directory")"
    if [[ "$name" != "$version" && "$name" != "$(previous_version)" ]]; then
      rm -rf "$directory"
    fi
  done

  echo "code-index $version, $PACKAGE@$digest"
  case ":$PATH:" in
    *":$(dirname "$LINK"):"*) ;;
    *) echo "add $(dirname "$LINK") to PATH" ;;
  esac
}

rollback() {
  local current previous
  refuse_foreign_link
  current="$(current_version)"
  previous="$(previous_version)"
  [[ -n "$current" ]] || die "code-index is not installed"
  [[ -n "$previous" && "$previous" != "$current" && -x "$VERSIONS/$previous/code-index" ]] ||
    die "there is no earlier version to go back to"
  switch_to "$previous"
  remember_previous "$current"
  echo "code-index $previous, was $current"
}

uninstall() {
  refuse_foreign_link
  rm -f "$LINK"
  rm -rf "$VERSIONS"
  if [[ "$1" == "--purge" ]]; then
    rm -rf "$DATA/projects"
    rm -f "$DATA/registry.json" "$DATA/registry.lock"
    [[ ! -d "$DATA" ]] || rmdir "$DATA" 2>/dev/null || echo "left other files in $DATA"
    echo "removed code-index, its project list and all indexes"
  else
    echo "removed code-index; project list and indexes stay in $DATA"
  fi
}

case "$#:${1:-}:${2:-}" in
  1:install: | 2:install:*) install_version "${2:-}" ;;
  1:rollback:) rollback ;;
  1:uninstall: | 2:uninstall:--purge) uninstall "${2:-}" ;;
  1:-h: | 1:--help:) usage ;;
  *) usage >&2; exit 2 ;;
esac
