#!/usr/bin/env bash
#MISE description="No Cyrillic outside platform/quality/cyrillic-allowlist.txt (platform/quality/no_cyrillic.mjs)"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"
exec node platform/quality/no_cyrillic.mjs "$@"
