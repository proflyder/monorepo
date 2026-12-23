#!/usr/bin/env bash
#MISE description="Print the documented rollback of one unit; it never changes anything"
#USAGE arg "<unit>" help="Unit to roll back (see `mise run units`)"
#USAGE complete "unit" run="node platform/mise-tasks/lib/units-cli.mjs ids"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
exec node "$ROOT/platform/mise-tasks/lib/ops.mjs" rollback "$@"
