#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FILES=(receive.py keep.py README.md setup.sh t3-backup.service t3-backup.path t3-backup.timer 60-inotify.conf)
COMMAND="/usr/bin/python3 -I /usr/local/lib/t3-backup/receive.py /var/lib/t3-backup/incoming"
DRY_RUN=false
TARGET=""

usage() {
  cat <<'USAGE'
Usage: install.sh [--dry-run] <ssh-target>

  --dry-run   print what would be sent without contacting the host

T3_BACKUP_SENDER_KEY_FILE  public SSH key that `hub backup init` printed
T3_BACKUP_FROM             addresses it may come from, as in sshd(8) from=
USAGE
}

while (($#)); do
  case "$1" in
    --dry-run) DRY_RUN=true ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "unknown option: $1" >&2; usage >&2; exit 2 ;;
    *) [[ -z "$TARGET" ]] || { echo "only one ssh target is supported" >&2; exit 2; }; TARGET="$1" ;;
  esac
  shift
done
[[ -n "$TARGET" ]] || { usage >&2; exit 2; }

key="$(cat "${T3_BACKUP_SENDER_KEY_FILE:?}")"
[[ "$key" =~ ^(ssh-ed25519\ [A-Za-z0-9+/=]+)(\ [^\"$'\n']*)?$ ]] || { echo "install: the sender key is not one ssh-ed25519 public key" >&2; exit 1; }
key="${BASH_REMATCH[1]}"
[[ "${T3_BACKUP_FROM:?}" =~ ^[0-9a-fA-F.:/,]+$ ]] || { echo "install: T3_BACKUP_FROM is not a list of addresses" >&2; exit 1; }

work="$(mktemp -d "${TMPDIR:-/tmp}/t3-backup.XXXXXX")"
trap 'rm -rf "$work"' EXIT
for file in "${FILES[@]}"; do cp "$HERE/$file" "$work/"; done
printf 'from="%s",command="%s",restrict %s\n' "$T3_BACKUP_FROM" "$COMMAND" "$key" > "$work/authorized_keys"

if $DRY_RUN; then
  echo "+ would send to $TARGET and run setup.sh as root:"
  (cd "$work" && ls)
  cat "$work/authorized_keys"
  exit 0
fi

SSH=(ssh)
[[ -z "${SSH_CONFIG:-}" ]] || SSH+=(-F "$SSH_CONFIG")
unpack='set -e; work=$(mktemp -d); trap "rm -rf \"$work\"" EXIT; tar -xf - -C "$work"; if [ "$(id -u)" = 0 ]; then bash "$work/setup.sh"; else sudo -n bash "$work/setup.sh"; fi'
COPYFILE_DISABLE=1 tar -C "$work" -cf - . | "${SSH[@]}" "$TARGET" "$unpack"
echo "the receiver of T3 copies is installed on $TARGET"
