#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
PACKAGE="ghcr.io/proflyder/mac-node-bundle"
REPOSITORY="proflyder/monorepo"
SIGNER="$REPOSITORY/.github/workflows/_native-publish.yml"
KUBECTL="$ROOT/platform/mise-tasks/kubectl.sh"
SSH_CONFIG="${SSH_CONFIG:-$HOME/.ssh/home-lab/config}"
LINUX_NODE=(pct exec 104 -- cat /etc/node/node.json)
PREFIX="/Library/AgentNode"
INSTALLED="$PREFIX/current/bin/mac-node"
RELAY=(-n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay)

VERSION=""
SETTINGS=""
PHONE=phone
PLAN_ONLY=0
DRAFT=()
DRAFT_CHOICE=""
NODE=mac
WORK=""
SAFE=""

usage() {
  cat <<'TEXT'
usage: mac-install.sh [--plan] [--version X.Y.Z] [--node NAME] [--phone NAME]
                      [--claude PATH] [--codex PATH] [--t3-port PORT] [--settings FILE]

  --plan       print the plan and stop
  --version    the newest release when not given
  --node       name of this Mac in the hub, "mac" when not given
  --phone      name of the phone that scans the QR code
  --settings   JSON with relay_address, relay_key, client_relay_address, android_app;
               taken from the Linux node when not given
TEXT
}

die() {
  echo "mac-install: $*" >&2
  exit 1
}

step() {
  echo "== $* ==" >&2
}

clean_up() {
  [[ -z "$SAFE" ]] || sudo -n /bin/rm -rf "$SAFE" || echo "mac-install: remove $SAFE as root" >&2
  [[ -z "$WORK" ]] || rm -rf "$WORK"
}
trap clean_up EXIT

sha256() {
  shasum -a 256 "$1" | cut -d' ' -f1
}

starts() {
  local status=0
  "$@" --version >/dev/null 2>&1 || status=$?
  [[ "$status" -eq 0 ]] ||
    die "$1 does not start on this Mac (exit code $status). If a security or management program blocked it, only its administrator can allow it. Stopped here"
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
  local anonymous="$WORK/registry.json" digest file
  echo '{}' > "$anonymous"
  if [[ -z "$VERSION" ]]; then
    VERSION="$(oras repo tags --registry-config "$anonymous" "$PACKAGE" |
      grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" ||
      die "no release found in $PACKAGE"
  fi
  [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like 0.1.7, got '$VERSION'"
  digest="$(oras resolve --registry-config "$anonymous" "$PACKAGE:$VERSION")" || die "version $VERSION is not published"
  [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || die "the registry returned no digest for $VERSION"
  step "release $VERSION, $digest"
  mkdir "$WORK/release" "$WORK/downloads"
  oras pull --registry-config "$anonymous" "$PACKAGE@$digest" -o "$WORK/release" >/dev/null ||
    die "download of $VERSION failed"
  BUNDLE="$WORK/release/mac-node-bundle-$VERSION.tar.gz"
  ADMIN="$WORK/release/mac-node"
  ATTESTATION="$WORK/attestation.json"
  (cd "$WORK/release" && shasum -a 256 -c SHA256SUMS >/dev/null) || die "a file does not match its checksum"
  for file in "$ADMIN" "$BUNDLE"; do
    gh attestation verify "$file" --repo "$REPOSITORY" --signer-workflow "$SIGNER" \
      --source-ref refs/heads/develop >/dev/null ||
      die "$(basename "$file") is not signed by the release workflow"
  done
  ADMIN_DIGEST="$(sha256 "$ADMIN")"
  gh api "repos/$REPOSITORY/attestations/sha256:$(sha256 "$BUNDLE")" > "$ATTESTATION"
  chmod 0755 "$ADMIN"
  starts "$ADMIN"
  "$ADMIN" verify --bundle "$BUNDLE" --attestation "$ATTESTATION" >&2
}

draft_config() {
  local package certificate relay_key
  if [[ -z "$SETTINGS" ]]; then
    SETTINGS="$WORK/settings.json"
    ssh -n -F "$SSH_CONFIG" pve "${LINUX_NODE[*]}" > "$SETTINGS" ||
      die "cannot read the relay settings from the Linux node; give them with --settings"
  fi
  relay_key="$("$KUBECTL" "${RELAY[@]}" key show)" || die "cannot ask the relay for its key"
  [[ "$(setting relay_key)" == "$relay_key" ]] || die "relay_key in the settings is not the key of the relay"
  package="$(setting android_app package)"
  certificate="$(setting android_app signing_certificate_sha256)"
  if [[ -n "$package" ]]; then
    DRAFT+=(--android-package "$package" --android-certificate "$certificate")
  fi
  "$ADMIN" draft --node "$NODE" --relay-key "$relay_key" --relay-address "$(setting relay_address)" \
    --client-relay-address "$(setting client_relay_address)" ${DRAFT[@]+"${DRAFT[@]}"} > "$CONFIG"
}

confirm() {
  local answer=""
  echo
  read -r -p "Do this? sudo asks for the password next. [y/N] " answer || true
  [[ "$answer" == [yY] ]] || die "nothing was changed"
}

download_components() {
  local name url
  while read -r name url; do
    [[ "$name" =~ ^[a-z0-9]+$ ]] || die "unexpected component name"
    step "download $name"
    curl -fL --proto '=https' --proto-redir '=https' --connect-timeout 15 -o "$WORK/downloads/$name" "$url" ||
      die "download of $name failed"
  done < <("$ADMIN" downloads --bundle "$BUNDLE")
}

place_admin() {
  SAFE="$(sudo /usr/bin/mktemp -d /var/root/agent-node.XXXXXX)"
  sudo /usr/bin/install -o root -g wheel -m 0755 "$ADMIN" "$SAFE/mac-node"
  [[ "$(sudo /usr/bin/shasum -a 256 "$SAFE/mac-node" | cut -d' ' -f1)" == "$ADMIN_DIGEST" ]] ||
    die "the installer changed while it was copied"
}

installed_version() {
  local target
  target="$(readlink "$PREFIX/current" 2>/dev/null || true)"
  echo "${target##*/}"
}

newer() {
  [[ "$1" != "$2" && "$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" == "$1" ]]
}

refresh_revocations() {
  sudo "$INSTALLED" revocations || true
}

bring_up() {
  local release=(--bundle "$BUNDLE" --attestation "$ATTESTATION" --downloads "$WORK/downloads") current
  current="$(installed_version)"
  if [[ -n "$current" && "$current" != "$VERSION" ]]; then
    download_components
    step "update $current to $VERSION"
    sudo "$INSTALLED" update "${release[@]}"
    refresh_revocations
  elif [[ -n "$current" ]] && sudo "$INSTALLED" self-check >/dev/null 2>&1; then
    step "version $VERSION is installed and healthy"
  else
    [[ -n "$current" ]] || download_components
    place_admin
    step "install $VERSION"
    sudo "$SAFE/mac-node" install --config "$CONFIG" "${release[@]}"
    refresh_revocations
  fi
}

join_relay() {
  if sudo "$INSTALLED" joined; then
    return
  fi
  step "join the relay"
  "$KUBECTL" "${RELAY[@]}" token create | sudo "$INSTALLED" join
}

enrol_phone() {
  local clients
  clients="$(sudo "$INSTALLED" status | awk '$1 == "clients" { print $2 }')"
  if [[ "${clients:-0}" != 0 ]]; then
    echo "$clients devices are enrolled. For one more: sudo $INSTALLED enrol --name NAME"
    return
  fi
  step "scan the code with the phone"
  sudo "$INSTALLED" enrol --name "$PHONE"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --plan) PLAN_ONLY=1; shift ;;
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --node) NODE="${2:?--node needs a value}"; DRAFT_CHOICE="$1"; shift 2 ;;
    --phone) PHONE="${2:?--phone needs a value}"; shift 2 ;;
    --settings) SETTINGS="${2:?--settings needs a value}"; DRAFT_CHOICE="$1"; shift 2 ;;
    --claude | --codex | --t3-port) DRAFT+=("$1" "${2:?$1 needs a value}"); DRAFT_CHOICE="$1"; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done

[[ "$(uname -sm)" == "Darwin arm64" ]] || die "this needs a Mac with Apple silicon"
[[ "$(id -u)" -ne 0 ]] || die "run this as the owner of the Mac, without sudo"
for tool in oras gh curl python3; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is missing: run \`mise install\`"
done
gh auth status >/dev/null 2>&1 || die "gh is not logged in: run \`gh auth login\`"
CONFIG="$PREFIX/node.json"
if [[ -f "$CONFIG" && -n "$DRAFT_CHOICE" ]]; then
  die "$DRAFT_CHOICE has no effect: change $CONFIG and run \`sudo $INSTALLED apply\`"
fi

if [[ ! -f "$CONFIG" ]]; then
  VERSION="${VERSION:-$(installed_version)}"
fi

umask 077
WORK="$(mktemp -d "${TMPDIR:-/tmp}/agent-node.XXXXXX")"
fetch_release
if [[ ! -f "$CONFIG" ]]; then
  CONFIG="$WORK/node.json"
  draft_config
fi
current="$(installed_version)"
if [[ -n "$current" ]] && newer "$current" "$VERSION"; then
  die "$current is installed and $VERSION is older: use rollback"
fi
"$ADMIN" plan --config "$CONFIG"
[[ "$PLAN_ONLY" -eq 0 ]] || exit 0
confirm
sudo -v
bring_up
join_relay
step "self-check"
sudo "$INSTALLED" self-check || die "a check failed: fix it and run this again"
enrol_phone
