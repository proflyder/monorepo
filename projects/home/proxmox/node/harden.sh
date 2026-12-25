#!/usr/bin/env bash
set -euo pipefail

export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL=C.UTF-8 DEBIAN_FRONTEND=noninteractive

PACKAGES=(bubblewrap ca-certificates curl git iproute2 jq nftables ripgrep unattended-upgrades unzip)
UNWANTED=(openssh-server postfix)
MASKED=(nftables.service ssh.service ssh.socket)

[[ $(id -u) == 0 ]] || { echo "error: run inside the container as root" >&2; exit 1; }

apt-get update -qq
apt-get install -y -qq --no-install-recommends "${PACKAGES[@]}"
apt-get purge -y -qq "${UNWANTED[@]}"
apt-get full-upgrade -y -qq
apt-get autoremove -y -qq --purge
apt-get clean

systemctl mask --now "${MASKED[@]}"
passwd --lock root
rm -rf /root/.ssh

listeners=$(ss -H -ltn | awk '$4 !~ /^(127\.|\[::1\])/ {print $4}')
if [[ -n $listeners ]]; then
  echo "error: the container listens on $listeners" >&2
  exit 1
fi
echo "hardened: no sshd, no listener, root password locked"
