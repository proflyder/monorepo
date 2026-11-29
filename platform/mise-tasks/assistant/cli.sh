#!/usr/bin/env bash
#MISE description="Interactive CLI agent of an agent-host instance inside its pod, with the same environment as its turns (home K3s via mise run kubectl)"
#USAGE arg "<instance>" help="agent-host instance: work or personal"
#USAGE flag "--channel <channel>" help="Channel whose MCP servers and tool policy to use (default: the app sessions channel)"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
instance="${usage_instance:?instance is required}"
[[ "$instance" =~ ^[a-z0-9-]+$ ]] || { echo "assistant:cli: invalid instance '$instance'" >&2; exit 2; }
args=(cli --config /etc/agent-host/agent.yaml --term "${TERM:-xterm-256color}")
[[ -n "${usage_channel:-}" ]] && args+=(--channel "$usage_channel")
exec "$ROOT/platform/mise-tasks/kubectl.sh" -n "agent-host-$instance" exec -it "deploy/agent-host-$instance" -c agent-host -- agent-host "${args[@]}"
