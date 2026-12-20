#!/usr/bin/env bash
#MISE description="CI check of several Bazel units: one keep-going bazel call over the union of their tests and build targets"
#USAGE arg "<units>" var=#true help="Bazel CI units (see `mise run units`)"
#USAGE complete "units" run="node platform/mise-tasks/lib/units-cli.mjs ids"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
exec node "$ROOT/platform/mise-tasks/lib/units-cli.mjs" ci-union "$@"
