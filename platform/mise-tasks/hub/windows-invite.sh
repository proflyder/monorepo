#!/usr/bin/env bash
#MISE description="Print a one-time invitation for a new hub node on a Windows PC"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
exec "$ROOT/projects/home/node/windows-invite.sh" "$@"
