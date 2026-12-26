#!/usr/bin/env bash
REPOSITORY="proflyder/monorepo"
SIGNER="$REPOSITORY/.github/workflows/_native-publish.yml"
KUBECTL="$ROOT/platform/mise-tasks/kubectl.sh"
RELAY=(-n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay)
SSH_CONFIG="${SSH_CONFIG:-$HOME/.ssh/home-lab/config}"
LINUX_NODE=(pct exec 104 -- cat /etc/node/node.json)
VERSION=""
SETTINGS=""
WORK=""

die() {
  echo "$(basename "$0" .sh): $*" >&2
  exit 1
}

step() {
  echo "== $* ==" >&2
}

clean_up() {
  [[ -z "$WORK" ]] || rm -rf "$WORK"
}
trap clean_up EXIT

make_work_folder() {
  umask 077
  WORK="$(mktemp -d "${TMPDIR:-/tmp}/agent-hub.XXXXXX")"
}

need() {
  local tool
  for tool in "$@"; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is missing: run \`mise install\`"
  done
}

need_github() {
  gh auth status >/dev/null 2>&1 || die "gh is not logged in: run \`gh auth login\`"
}

sha256() {
  shasum -a 256 "$1" | cut -d' ' -f1
}

setting() {
  python3 - "$SETTINGS" "$@" <<'PYTHON'
import json
import sys

value = json.load(open(sys.argv[1], encoding="utf-8"))
for key in sys.argv[2:]:
    value = value.get(key, "") if isinstance(value, dict) else ""
print(value)
PYTHON
}

fetch_release() {
  local product="$1" program="$2" package="ghcr.io/proflyder/$1" anonymous="$WORK/registry.json" digest file
  echo '{}' > "$anonymous"
  if [[ -z "$VERSION" ]]; then
    VERSION="$(oras repo tags --registry-config "$anonymous" "$package" |
      grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" ||
      die "no release found in $package"
  fi
  [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like 0.1.7, got '$VERSION'"
  digest="$(oras resolve --registry-config "$anonymous" "$package:$VERSION")" || die "version $VERSION is not published"
  [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || die "the registry returned no digest for $VERSION"
  step "release $VERSION, $digest"
  mkdir "$WORK/release"
  oras pull --registry-config "$anonymous" "$package@$digest" -o "$WORK/release" >/dev/null ||
    die "download of $VERSION failed"
  BUNDLE="$WORK/release/$product-$VERSION.tar.gz"
  PROGRAM="$WORK/release/$program"
  (cd "$WORK/release" && shasum -a 256 -c SHA256SUMS >/dev/null) || die "a file does not match its checksum"
  for file in "$PROGRAM" "$BUNDLE"; do
    gh attestation verify "$file" --repo "$REPOSITORY" --signer-workflow "$SIGNER" \
      --source-ref refs/heads/develop >/dev/null ||
      die "$(basename "$file") is not signed by the release workflow"
  done
}

read_settings() {
  if [[ -z "$SETTINGS" ]]; then
    SETTINGS="$WORK/settings.json"
    ssh -n -F "$SSH_CONFIG" pve "${LINUX_NODE[*]}" > "$SETTINGS" ||
      die "cannot read the relay settings from the Linux node; give them with --settings"
  fi
  RELAY_KEY="$("$KUBECTL" "${RELAY[@]}" key show)" || die "cannot ask the relay for its key"
  [[ "$(setting relay_key)" == "$RELAY_KEY" ]] || die "relay_key in the settings is not the key of the relay"
}
