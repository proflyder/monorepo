#!/usr/bin/env bash
#MISE description="Agent setup: skill frontmatter, CLAUDE.md import, AGENTS.md size (platform/quality/agent_setup.mjs)"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"
exec node platform/quality/agent_setup.mjs "$@"
