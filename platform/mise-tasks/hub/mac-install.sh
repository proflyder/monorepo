#!/usr/bin/env bash
#MISE description="Make this Mac a node of the agent hub: newest signed release, plan, one question, install, QR code"
#MISE raw=true
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
exec "$ROOT/projects/home/node/mac-install.sh" "$@"
