#!/usr/bin/env bash
#MISE description="Install/refresh the receiver of T3 thread copies on the K3s node (--dry-run)"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
export SSH_CONFIG="${SSH_CONFIG:-$HOME/.ssh/home-lab/config}"
exec "$ROOT/platform/workstation/fnox.sh" -P t3-backup exec -- "$ROOT/projects/home/backup/t3/install.sh" "$@" k3s
