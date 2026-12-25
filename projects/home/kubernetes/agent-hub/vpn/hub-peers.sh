#!/usr/bin/env bash
set -euo pipefail
umask 077

WG_DIR=${WG_DIR:-/etc/wireguard}
NFT_BIN=${NFT_BIN:-/usr/sbin/nft}
RELAY=
PORTS=
IFACE=wg0
APPLY=0

usage() {
  cat <<'EOF'
Usage: hub-peers.sh --relay IP --ports GUARD,CLIENT [--iface NAME] [--apply]

Prints nftables rules that let WireGuard peers reach only the agent hub ports,
except the peers whose public keys are in $WG_DIR/full-access.keys (one per
line). Addresses come from $WG_DIR/peers.json, which wg-peer-sync writes.

  --apply  load the rules; without it nothing changes
EOF
}

die() { echo "error: $*" >&2; exit 1; }

while (($#)); do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --apply) APPLY=1; shift; continue ;;
    --relay|--ports|--iface) (($# >= 2)) || die "$1 needs a value" ;;
    *) usage >&2; die "unknown argument: $1" ;;
  esac
  case "$1" in
    --relay) RELAY=$2 ;;
    --ports) PORTS=$2 ;;
    --iface) IFACE=$2 ;;
  esac
  shift 2
done

[[ $RELAY =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] || die "--relay must be an IPv4 address"
[[ $PORTS =~ ^[0-9]{1,5},[0-9]{1,5}$ ]] || die "--ports must be two ports"
[[ $IFACE =~ ^[a-z0-9]+$ ]] || die "--iface is invalid"

KEYS=$WG_DIR/full-access.keys
PEERS=$WG_DIR/peers.json
[[ -s $KEYS ]] || die "$KEYS is missing or empty; without it every device would lose the LAN"
[[ -s $PEERS ]] || die "$PEERS is missing"
bad=$(grep -cvE '^[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$' "$KEYS" || true)
[[ $bad == 0 ]] || die "$KEYS has $bad lines that are not WireGuard public keys"

full=$(jq -er --rawfile keys "$KEYS" '
  ($keys | split("\n")) as $full
  | [.peers[] | select(.publicKey as $key | $full | index($key)) | .allowedIp
     | if test("^[0-9]{1,3}(\\.[0-9]{1,3}){3}/32$") then rtrimstr("/32")
       else error("unexpected address in the peer list") end]
  | join(", ")' "$PEERS")
[[ -n $full ]] || die "no current peer has a key from $KEYS"

rules=$(cat <<EOF
table inet vpn_hub
delete table inet vpn_hub
table inet vpn_hub {
  set full_access {
    type ipv4_addr
    elements = { $full }
  }
  chain forward {
    type filter hook forward priority filter - 10; policy accept;
    iifname != "$IFACE" accept
    ip saddr @full_access accept
    ip daddr $RELAY tcp dport { ${PORTS/,/, } } accept
    counter drop
  }
  chain input {
    type filter hook input priority filter - 10; policy accept;
    iifname != "$IFACE" accept
    ip saddr @full_access accept
    counter drop
  }
}
EOF
)

if ((APPLY)); then
  printf '%s\n' "$rules" | "$NFT_BIN" -f -
else
  printf '%s\n' "$rules"
fi
