#!/usr/bin/env bash
#MISE description="Sign the CLI agent of an agent-host instance in, interactively inside its pod (home K3s via mise run kubectl)"
#USAGE arg "<instance>" help="agent-host instance: work or personal"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
instance="${usage_instance:?instance is required}"
[[ "$instance" =~ ^[a-z0-9-]+$ ]] || { echo "assistant:login: invalid instance '$instance'" >&2; exit 2; }
exec "$ROOT/platform/mise-tasks/kubectl.sh" -n "agent-host-$instance" exec -it "deploy/agent-host-$instance" -c agent-host -- agent-host login --config /etc/agent-host/agent.yaml
