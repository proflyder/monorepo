#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ACCOUNT=t3-backup
LIBRARY=/usr/local/lib/t3-backup
STATE=/var/lib/t3-backup
RCLONE_CONFIG=/var/lib/offsite-backup/rclone.conf

[[ $EUID == 0 ]] || { echo "setup: run as root" >&2; exit 1; }
[[ -f $RCLONE_CONFIG ]] || { echo "setup: install the offsite backup first, $RCLONE_CONFIG is missing" >&2; exit 1; }
command -v rclone >/dev/null || { echo "setup: rclone is missing" >&2; exit 1; }

getent passwd "$ACCOUNT" >/dev/null ||
  useradd --system --user-group --no-create-home --home-dir "$STATE/home" --shell /bin/sh "$ACCOUNT"
usermod --password '*' "$ACCOUNT"

install -d -o root -g root -m 0755 "$LIBRARY" "$STATE" "$STATE/home" "$STATE/home/.ssh" /var/lib/node-exporter-textfile
install -d -o root -g root -m 0700 "$STATE/kept"
install -d -o "$ACCOUNT" -g "$ACCOUNT" -m 0700 "$STATE/incoming"
install -o root -g root -m 0644 "$HERE/receive.py" "$HERE/keep.py" "$HERE/README.md" "$LIBRARY/"
install -o root -g root -m 0644 "$HERE/authorized_keys" "$STATE/home/.ssh/authorized_keys"
install -o root -g root -m 0644 "$HERE"/t3-backup.{service,path,timer} /etc/systemd/system/

install -o root -g root -m 0644 "$HERE/60-inotify.conf" /etc/sysctl.d/60-inotify.conf
sysctl --quiet --load=/etc/sysctl.d/60-inotify.conf

systemctl daemon-reload
systemctl enable t3-backup.path t3-backup.timer
for unit in t3-backup.path t3-backup.timer; do
  if ! systemctl restart "$unit" || ! systemctl is-active --quiet "$unit"; then
    echo "setup: $unit does not run, see: systemctl status $unit" >&2
    exit 1
  fi
done
systemctl start t3-backup.service
echo "host key: $(cut -d' ' -f1,2 /etc/ssh/ssh_host_ed25519_key.pub)"
