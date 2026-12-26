#!/usr/bin/env bash
#MISE description="Check the newest release and print the line that installs the hub node on a Windows PC; installs nothing here"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
exec "$ROOT/projects/home/node/windows-command.sh" "$@"
