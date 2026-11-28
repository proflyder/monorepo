# Hermes

The personal assistant instance lives in [`personal/`](personal/README.md):
`HelmRelease/runtime` (`projects/home-assistant/deploy/chart`), Deployment
`hermes` with `hostNetwork` in `home-assistant`, local PV `runtime-hermes`,
secrets `secret/k8s/home-assistant/hermes-*` via `ClusterSecretStore`.

The work assistant is not Hermes: it is agent-host
([`solutions/agent-host`](../../../solutions/agent-host/README.md)), deployed
from [`projects/home/kubernetes/agent-host`](../../home/kubernetes/agent-host/README.md).
The plan to move the personal instance onto agent-host is in the agent-host
README («План миграции личного экземпляра»).

## Live names of the personal instance

The personal instance keeps these names until it moves; each rename loses
state or breaks consumers:

| Live name | Why it stays | Step when it moves |
|---|---|---|
| namespace `home-assistant`, Deployment `hermes` | voice-proxy and the chat relay share the Pod; the health exporter, smoke and mcp-gateway address it by name | install the agent-host chart with `instance: personal` and switch voice-proxy and the chat relay to its API, then drop Hermes from `runtime` |
| local PV `runtime-hermes` (`/srv/k3s/volumes/runtime-hermes`) | it holds sessions, memory and `auth.json`; a new PVC would start empty | a new PVC: agent-host keeps its own state and sessions start fresh; the old PV stays untouched for rollback |
| `secret/k8s/home-assistant/hermes-{environment,config,chat-relay}` | Alertmanager, mcp-gateway and ha-config-sync read the same entries | copy values to `secret/k8s/agent-host-personal/*`, switch every consumer, then remove the old entries |
| `ClusterSecretStore openbao` for the personal instance | the namespace hosts other services | namespaced `SecretStore` with role `agent-host-personal-eso` (add `personal` to `ISOLATED_AGENT_HOST_INSTANCES`) |
