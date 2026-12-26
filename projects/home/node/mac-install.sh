#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
source "$ROOT/projects/home/node/workstation.sh"
PREFIX="$HOME/AgentHub"
HUB="$PREFIX/hub"
CHECKS=10

PHONE=phone
PLAN_ONLY=0
DRAFT=()
DRAFT_CHOICE=""
NODE=mac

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

starts() {
  local status=0
  "$@" --version >/dev/null 2>&1 || status=$?
  [[ "$status" -eq 0 ]] ||
    die "$1 does not start on this Mac (exit code $status). If a security or management program blocked it, only its administrator can allow it. Stopped here"
}

fetch_and_verify() {
  fetch_release mac-node-bundle mac-node
  mkdir "$WORK/downloads"
  ADMIN="$PROGRAM"
  ATTESTATION="$WORK/attestation.json"
  gh api "repos/$REPOSITORY/attestations/sha256:$(sha256 "$BUNDLE")" > "$ATTESTATION"
  chmod 0755 "$ADMIN"
  starts "$ADMIN"
  "$ADMIN" verify --bundle "$BUNDLE" --attestation "$ATTESTATION" >&2
}

draft_config() {
  local package certificate
  read_settings
  package="$(setting android_app package)"
  certificate="$(setting android_app signing_certificate_sha256)"
  if [[ -n "$package" ]]; then
    DRAFT+=(--android-package "$package" --android-certificate "$certificate")
  fi
  "$ADMIN" draft --node "$NODE" --relay-key "$RELAY_KEY" --relay-address "$(setting relay_address)" \
    --client-relay-address "$(setting client_relay_address)" ${DRAFT[@]+"${DRAFT[@]}"} > "$CONFIG"
}

confirm() {
  local answer=""
  echo
  read -r -p "Do this? [y/N] " answer || true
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

installed_version() {
  local target
  target="$(readlink "$PREFIX/current" 2>/dev/null || true)"
  echo "${target##*/}"
}

newer() {
  [[ "$1" != "$2" && "$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" == "$1" ]]
}

place_version() {
  local release=(--bundle "$BUNDLE" --attestation "$ATTESTATION" --downloads "$WORK/downloads") current
  current="$(installed_version)"
  if [[ -n "$current" && "$current" != "$VERSION" ]]; then
    download_components
    step "update $current to $VERSION"
    "$HUB" update "${release[@]}"
  elif [[ -z "$current" || ! -f "$PREFIX/node.json" ]]; then
    [[ -n "$current" ]] || download_components
    step "install $VERSION"
    "$ADMIN" install --config "$CONFIG" "${release[@]}"
  else
    step "version $VERSION is installed"
  fi
}

bring_up() {
  if "$HUB" joined; then
    step "start"
    "$HUB" start
  else
    step "join the relay and start"
    "$KUBECTL" "${RELAY[@]}" token create | "$HUB" join
  fi
}

check() {
  local attempt
  step "self-check"
  for ((attempt = 1; attempt < CHECKS; attempt++)); do
    if "$HUB" self-check >/dev/null 2>&1; then
      break
    fi
    sleep 3
  done
  "$HUB" self-check || die "a check failed: fix it and run this again. To stop the node: $HUB stop"
}

enrol_phone() {
  local clients
  clients="$("$HUB" status | awk '$1 == "clients" { print $2 }')"
  if [[ "${clients:-0}" != 0 ]]; then
    echo "$clients devices are enrolled. For one more: $HUB enrol --name NAME"
    return
  fi
  step "scan the code with the phone"
  "$HUB" enrol --name "$PHONE"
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
need oras gh curl python3
need_github
CONFIG="$PREFIX/node.json"
if [[ -f "$CONFIG" && -n "$DRAFT_CHOICE" ]]; then
  die "$DRAFT_CHOICE has no effect: change $CONFIG, then run \`$HUB stop\` and \`$HUB start\`"
fi

if [[ ! -f "$CONFIG" ]]; then
  VERSION="${VERSION:-$(installed_version)}"
fi

make_work_folder
fetch_and_verify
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
place_version
bring_up
check
enrol_phone
