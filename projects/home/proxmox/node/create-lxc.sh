#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=../versions.sh
# shellcheck disable=SC1091
source "$SCRIPT_DIR/../versions.sh"

CTID=104
HOSTNAME=node
BRIDGE=vmbr0
IFACE=eth0
STORAGE=local-lvm
TEMPLATE_STORAGE=local
MEMORY=8192
SWAP=2048
CORES=6
CPU_UNITS=50
DISK=64
PREFIX=24
TIMEZONE=Asia/Almaty
STARTUP=order=4,up=30,down=60
IP=
GATEWAY=
DNS=
MAC=
TEMPLATE=$DEBIAN_LXC_TEMPLATE
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: create-lxc.sh --ip ADDRESS --gateway ADDRESS --dns ADDRESS --mac MAC [options]

Required (real values come from secrets/NETWORK.md):
  --ip ADDRESS          static IPv4 address for the container, e.g. 192.0.2.31
  --gateway ADDRESS     LAN gateway, e.g. 192.0.2.1
  --dns ADDRESS         DNS server, e.g. 192.0.2.1
  --mac MAC             fixed interface MAC for the router DHCP reservation,
                        e.g. 02:00:00:00:00:31

Options:
  --ctid N              container ID (default 104)
  --hostname NAME       hostname (default node)
  --prefix N            IPv4 prefix length (default 24)
  --bridge NAME         Proxmox bridge (default vmbr0)
  --iface NAME          interface inside the container (default eth0)
  --storage NAME        rootfs storage (default local-lvm)
  --template-storage N  storage for the Debian template (default local)
  --template NAME       template file name (default from versions.sh)
  --memory MiB          RAM (default 8192)
  --swap MiB            swap (default 2048)
  --cores N             vCPUs (default 6)
  --disk GiB            disk size (default 64)
  --timezone NAME       container timezone (default Asia/Almaty)
  --startup SPEC        PVE startup policy (default order=4,up=30,down=60)
  --dry-run             validate and print the pct command, create nothing
EOF
}

die() { echo "error: $*" >&2; exit 1; }

while (($#)); do
  case "$1" in
    --ctid) CTID=$2; shift 2 ;;
    --hostname) HOSTNAME=$2; shift 2 ;;
    --ip) IP=$2; shift 2 ;;
    --prefix) PREFIX=$2; shift 2 ;;
    --gateway) GATEWAY=$2; shift 2 ;;
    --dns) DNS=$2; shift 2 ;;
    --mac) MAC=$2; shift 2 ;;
    --bridge) BRIDGE=$2; shift 2 ;;
    --iface) IFACE=$2; shift 2 ;;
    --storage) STORAGE=$2; shift 2 ;;
    --template-storage) TEMPLATE_STORAGE=$2; shift 2 ;;
    --template) TEMPLATE=$2; shift 2 ;;
    --memory) MEMORY=$2; shift 2 ;;
    --swap) SWAP=$2; shift 2 ;;
    --cores) CORES=$2; shift 2 ;;
    --disk) DISK=$2; shift 2 ;;
    --timezone) TIMEZONE=$2; shift 2 ;;
    --startup) STARTUP=$2; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; die "unknown argument: $1" ;;
  esac
done

[[ -n $IP && -n $GATEWAY && -n $DNS && -n $MAC ]] || {
  usage >&2
  die "--ip, --gateway, --dns and --mac are required"
}
[[ $CTID =~ ^[0-9]+$ ]] || die "invalid CTID"
if ! [[ $PREFIX =~ ^[0-9]+$ ]] || ((PREFIX < 1 || PREFIX > 32)); then
  die "invalid prefix"
fi
if ! [[ $MEMORY =~ ^[0-9]+$ ]] || ((MEMORY < 1)); then
  die "invalid memory"
fi
[[ $SWAP =~ ^[0-9]+$ ]] || die "invalid swap"
if ! [[ $CORES =~ ^[0-9]+$ ]] || ((CORES < 1)); then
  die "invalid cores"
fi
if ! [[ $DISK =~ ^[0-9]+$ ]] || ((DISK < 1)); then
  die "invalid disk"
fi
[[ $IP =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] || die "invalid IPv4 address: $IP"
[[ $GATEWAY =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] ||
  die "invalid gateway: $GATEWAY"
[[ $DNS =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] || die "invalid DNS: $DNS"
[[ $MAC =~ ^([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}$ ]] ||
  die "invalid MAC address: $MAC"
[[ -n $STARTUP ]] || die "startup policy cannot be empty"

pct_args=(
  create "$CTID" "$TEMPLATE_STORAGE:vztmpl/$TEMPLATE"
  --hostname "$HOSTNAME"
  --cores "$CORES"
  --cpuunits "$CPU_UNITS"
  --memory "$MEMORY"
  --swap "$SWAP"
  --rootfs "$STORAGE:$DISK"
  --net0 "name=$IFACE,bridge=$BRIDGE,ip=$IP/$PREFIX,gw=$GATEWAY,hwaddr=$MAC"
  --nameserver "$DNS"
  --onboot 1
  --startup "$STARTUP"
  --timezone "$TIMEZONE"
  --unprivileged 1
  --features nesting=1
  --ostype debian
  --description "agent node, managed from projects/home/proxmox/node; keep out of vzdump"
)

if ((DRY_RUN)); then
  printf 'pct'
  printf ' %q' "${pct_args[@]}"
  printf '\n'
  exit 0
fi

[[ $(id -u) == 0 ]] || die "run on the Proxmox host as root"

if pct status "$CTID" >/dev/null 2>&1; then
  echo "CT $CTID already exists; leaving it unchanged."
  exit 0
fi

if ping -c1 -W1 "$IP" >/dev/null 2>&1; then
  die "$IP is already answering ping"
fi
if ip neigh show "$IP" 2>/dev/null | grep -qE 'REACHABLE|DELAY|PROBE'; then
  die "$IP has a live ARP neighbour"
fi
if command -v arping >/dev/null 2>&1; then
  if arping -c1 -w2 -I "$BRIDGE" "$IP" >/dev/null 2>&1; then
    die "$IP answered ARP on $BRIDGE"
  fi
fi

if ! pveam list "$TEMPLATE_STORAGE" | awk '{print $1}' |
  grep -qx "$TEMPLATE_STORAGE:vztmpl/$TEMPLATE"; then
  pveam update >/dev/null
  pveam download "$TEMPLATE_STORAGE" "$TEMPLATE"
fi

pct "${pct_args[@]}"

pct start "$CTID"
for _ in $(seq 1 60); do
  if pct exec "$CTID" -- true >/dev/null 2>&1; then break; fi
  sleep 1
done
pct exec "$CTID" -- true >/dev/null 2>&1 || die "CT $CTID did not start"

pct push "$CTID" "$SCRIPT_DIR/harden.sh" /root/harden.sh --perms 700
pct exec "$CTID" -- /root/harden.sh

echo "CT $CTID ($HOSTNAME) created: $IP/$PREFIX gw $GATEWAY, onboot=1, startup $STARTUP"
echo "Next: install the node bundle, see projects/home/node/README.md."
