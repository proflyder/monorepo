#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NFT_BIN=${NFT_BIN:-/usr/sbin/nft}
TARGET=/etc/home-agent-hub.nft
UNIT=home-agent-hub-firewall.service
LAN_CIDR=
GUARD_PORT=
CLIENT_PORT=

usage() {
  cat <<'EOF'
Usage: apply.sh --lan-cidr CIDR --guard-port PORT --client-port PORT

Installs the agent hub NodePort filter and the systemd unit that loads it
before K3s. Run it on the K3s node as root. It replaces only its own table.

  --lan-cidr CIDR     sources that may connect; VPN clients arrive from the LAN
                      address of the VPN container
  --guard-port PORT   HUB_GUARD_NODE_PORT
  --client-port PORT  HUB_CLIENT_NODE_PORT
EOF
}

die() { echo "error: $*" >&2; exit 1; }

while (($#)); do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --lan-cidr|--guard-port|--client-port) (($# >= 2)) || die "$1 needs a value" ;;
    *) usage >&2; die "unknown argument: $1" ;;
  esac
  case "$1" in
    --lan-cidr) LAN_CIDR=$2 ;;
    --guard-port) GUARD_PORT=$2 ;;
    --client-port) CLIENT_PORT=$2 ;;
  esac
  shift 2
done

valid_port() { [[ $1 =~ ^[0-9]{5}$ ]] && (($1 >= 30000 && $1 <= 32767)); }

[[ $LAN_CIDR =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}/([89]|[12][0-9]|3[0-2])$ ]] ||
  die "--lan-cidr must be an IPv4 network of /8 or smaller"
valid_port "$GUARD_PORT" || die "--guard-port must be a NodePort"
valid_port "$CLIENT_PORT" || die "--client-port must be a NodePort"
[[ $GUARD_PORT != "$CLIENT_PORT" ]] || die "the two ports must differ"
[[ $(id -u) == 0 ]] || die "run as root"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
{
  echo "define lan_cidr = $LAN_CIDR"
  echo "define hub_ports = { $GUARD_PORT, $CLIENT_PORT }"
  cat "$DIR/rules.nft"
} >"$tmp/rules.nft"

"$NFT_BIN" -c -f "$tmp/rules.nft"
install -m 0644 "$tmp/rules.nft" "$TARGET"
install -m 0644 "$DIR/$UNIT" "/etc/systemd/system/$UNIT"
"$NFT_BIN" -f "$TARGET"
"$NFT_BIN" list table inet home_agent_hub >/dev/null
systemctl daemon-reload
systemctl enable "$UNIT" >/dev/null
echo "agent hub NodePort filter installed from $TARGET"
