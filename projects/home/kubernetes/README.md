# Home Kubernetes

One K3s server/worker in an Ubuntu VM on Proxmox. It runs GigaAM, Whisper,
Piper, voice-proxy, the scheduler and HA executors, intercom, OpenBao/ESO,
mcp-gateway, agent-host, Nexus, observability and HTTPS ingress. HA Core, Music
Assistant and Matter Server live in the HAOS VM; Pulsar and the BLE gateway run
on the station. Chart and image versions: `versions.sh`. Facts (addresses,
resources, add-on versions): `docs/STATE.md`; network: `docs/NETWORK.md`;
operations and recovery: `docs/KUBERNETES-OPERATIONS.md`.

## Who applies what

- **Flux** (`flux/`): the platform (ESO, then cert-manager, then Traefik, then
  routes), observability, Vaultwarden, Nexus, pve-exporter and every
  application unit (images come from the pins branch). Change it only by
  merging to `develop`; Flux reverts a manual `kubectl apply` or Helm change.
- **By hand**: `openbao/`, the host firewall (`management-firewall/`,
  `voice-firewall/`, `scheduler/nft/`), Cloudflare DNS and the storage of the
  `runtime` chart.

| Path | Contents |
|---|---|
| [flux/](flux/) | GitOps, pins, private Flux values |
| [openbao/](openbao/) | secret server |
| [external-secrets/](external-secrets/) | ESO and `ClusterSecretStore/openbao` |
| [ingress/](ingress/) | Traefik, cert-manager, shared routes |
| `observability/` | kube-prometheus-stack, Loki, Alloy, rules; dashboards live in `projects/home-assistant/observability/` |
| [vaultwarden/](vaultwarden/), [nexus/](nexus/) | password manager, CI artifact cache |
| [scheduler/](scheduler/), [mcp-gateway/](mcp-gateway/), [intercom/](intercom/), [phone-push/](phone-push/), [wakegrant/](wakegrant/), [agent-hub/](agent-hub/), [currency-bot/](currency-bot/), [ha-config-sync/](ha-config-sync/), [pve-exporter/](pve-exporter/), [secrets-gateway/](secrets-gateway/), [station-updater/](station-updater/) | application units |
| [agent-host/](agent-host/) | assistants: `work` and `personal` instances |
| [management-firewall/](management-firewall/), [voice-firewall/](voice-firewall/) | nftables on the K3s node |

The `runtime` chart (STT/TTS, voice-proxy): `projects/home-assistant/deploy/README.md`.

## Manual tools

Flux does not apply the `runtime` chart storage (static PV/PVC):

```bash
RUNTIME_PRIVATE_VALUES=/private/path/runtime-values.yaml \
HEALTH_EXPORTER_IMAGE=ghcr.io/proflyder/health-exporter@sha256:… \
KUBECONFIG=… ./projects/home/kubernetes/apply-runtime.sh
```

DNS-only A record for a private name (`ha`, `grafana`, `alarms`, `control`,
`currency`, `intercom`, `secrets`, `passwords`, `vault`, `nexus`):

```bash
mise run secrets:file home/vpn/cloudflare.env
python3 projects/home/kubernetes/cloudflare_dns.py \
  secrets/home/vpn/cloudflare.env <host>.<home-domain> <node-lan-ip>
mise run secrets:clean
```

`ctl.sh` shows status and logs on the node itself (`sudo k3s kubectl`).

## Limits

- `/srv/k3s` is the VM's local disk (data dir `/srv/k3s/runtime`). PVCs use
  `local-retain` or a static local PV with Retain. Nothing is replicated.
- API, kubelet and node metrics are closed to the plain LAN
  (`management-firewall/`) and to VPN clients, which arrive with the address of
  the VPN container. Reach them through `mise run kubectl` (SSH tunnel).
- Never run two Helm operations on one release at the same time.
