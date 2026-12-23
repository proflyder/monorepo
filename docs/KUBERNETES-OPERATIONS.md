# Kubernetes: the K3s VM

One node in VM 101. Versions, contents and addresses: `STATE.md`; real
addresses: `secrets/NETWORK.md`. Components have their own READMEs:
`projects/home/kubernetes/{flux,ingress,openbao,external-secrets,vaultwarden,nexus,mcp-gateway,currency-bot}/README.md`.

## Access

```bash
mise run kubectl -- get pods -A
mise run helm -- -n home-assistant history runtime
ssh -F ~/.ssh/home-lab/config k3s 'sudo -n k3s kubectl get pods -A'
```

Bare `kubectl`/`helm` on the workstation points at other clusters; do not use
them. The API `6443`, kubelet `10250`, node-exporter `9100`, health `9116` and
VXLAN `8472/udp` are closed to the plain LAN by the host firewall
(`projects/home/kubernetes/management-firewall/`, manual). `80/443` are open to
LAN/VPN and served by Traefik (`Middleware/home-allowlist`).

## Data

- `/srv/k3s/runtime`: K3s data, containerd, datastore (SQLite).
- `/srv/k3s/volumes/*`: app PVs (local-path, `Retain`), including
  `openbao{,-backups}`.
- `/srv/k3s/recovery`: restricted recovery files.
- `runtime-ha`: archive of the old HA Container, not an active writer.

ESO creates application Secrets from OpenBao `secret/k8s/<namespace>/<name>`;
local files in `secrets/` are bootstrap only.

## GitOps

Flux follows `develop`; `deploy-home` only pins verified digests into the
`deploy/home-apps` branch (`ConfigMap/home-app-images`). Under Flux: `platform`
(ESO, cert-manager, Traefik, routes), `observability`, Vaultwarden, Nexus and
the `app-*` units. OpenBao, the host firewall and Cloudflare DNS are manual. A
manual `kubectl apply` of a Flux object gets overwritten.

```bash
mise run kubectl -- get kustomizations,helmreleases,gitrepositories -A
mise run kubectl -- -n flux-system annotate kustomization flux-system \
  reconcile.fluxcd.io/requestedAt="$(date +%s)" --overwrite
mise run kubectl -- -n flux-system patch kustomization/<name> \
  --type=merge -p '{"spec":{"suspend":true}}'
```

The last command freezes a unit; `"suspend":false` resumes it. Bootstrap,
rollback, `flux-settings` keys and secrets:
`projects/home/kubernetes/flux/README.md`.

## Runtime chart: storage and workloads

The chart `projects/home-assistant/deploy/chart` has two owners:

- PV/PVC (the `storage` block of the private values) are applied by the admin
  with `projects/home/kubernetes/apply-runtime.sh` (`kubectl apply`, the only
  way to change storage). The script stops there; `--bootstrap` also installs
  the Helm release and is only for a cluster without Flux. The volumes are
  cluster-scoped, `Retain`, and marked `helm.sh/resource-policy: keep`.
- Everything else is `HelmRelease/runtime` (Flux, `targetNamespace:
  home-assistant`). `Secret/runtime-values` carries no `storage`, so Helm needs
  no PersistentVolume rights.

On a clean install run `apply-runtime.sh` first, then Flux rolls the workloads.
The private values (`RUNTIME_PRIVATE_VALUES`) must render the same as live:
an empty diff and exit code 0. `helm get values` has no `storage`, and
`--dry-run=server` is not enough. With a non-empty diff fix the private file
first, or `apply-runtime.sh` will touch unrelated objects:

```bash
mise run helm -- template runtime projects/home-assistant/deploy/chart \
  -n home-assistant -f "$RUNTIME_PRIVATE_VALUES" \
  | mise run kubectl -- diff -n home-assistant -f -
```

Before a change: backup, compare image digests, never change models, API and
storage schema at once. One Deployment is one writer. Helm rollback does not
roll back SQLite, auth or state.

## voice-proxy and health exporter autodeploy

Unit `voice-runtime` (Bazel images `voice-proxy`, `health-exporter`,
`home-deploy`) is rolled by Flux (`app-voice-runtime`) through
`HelmRelease/runtime`:

1. `valuesFrom` reads `Secret/runtime-values` (ESO from
   `secret/k8s/flux-system/runtime-values`, field `values`): STT/TTS and the
   exporter; the chart renders only workloads in `privateWorkloads`.
2. HelmRelease values include `voiceProxy` (`${VOICE_PROXY_IMAGE}`,
   `${HAOS_IP}`); a postRenderer pins `${HEALTH_EXPORTER_IMAGE}`, the smoke uses
   `${HOME_DEPLOY_IMAGE}`. An unchanged digest causes no rollout.
3. A post-upgrade hook (`chart/templates/smoke-hook.yaml`,
   `home-deploy assist-smoke`) checks Assist through `conversation.assistant`
   (voice-proxy to agent-host-personal); the HA token comes from Secret
   `ha-bridge-ha`.
4. `remediation.strategy: rollback` restores the previous revision on failure.

Rollback: revert the pins or the PR (plan: `mise run rollback
voice-runtime`). Emergency path: `mise run helm -- -n home-assistant rollback
runtime <revision>`.

## Observability

Grafana on LAN `http://192.0.2.27:30300/`, HTTPS
`https://grafana.home.example.com/`; admin password in
`secret/k8s/monitoring/grafana-admin`. Loki and Prometheus are not published.
Dashboards: `projects/home-assistant/observability/chart/dashboards/`
(ConfigMap to sidecar).

```bash
mise run kubectl -- -n monitoring port-forward svc/monitoring-prometheus 19090:9090
mise run kubectl -- -n monitoring port-forward svc/loki 13100:3100
```

The Flux alerts (`FluxKustomizationNotReady`, `HelmReleaseNotReady`,
`PinsStale` in `observability/rules/prometheusrule-flux.yaml`) read
`gotk_resource_info`, built by kube-state-metrics `customResourceState`
(`observability/values/prometheus.yaml`), because the Flux controllers do not
export Ready themselves. Labels: `customresource_kind`, `exported_namespace`,
`name`, `ready`, `suspended`. A missing path means a missing label, so the rules
compare with `!=`. Test:
`python3 -m unittest discover -s projects/home/kubernetes/observability -p 'test_*.py' -v`.

HAOS is wired through Service `monitoring/home-assistant-external` plus an
EndpointSlice; when its IP changes update `HAOS_ADDRESS` in `flux-settings`.

## Backup and restore

- Keep: the cluster SQLite snapshot, server token, TLS/creds, app PVCs.
  Without the server token the datastore cannot be restored.
- Take SQLite snapshots through the backup API and check `integrity_check`.
- Images are public digest-pinned GHCR packages; if they are gone, see
  "GHCR artifacts and CI releases" in `OPERATIONS.md`.
- Full restore: rebuild Ubuntu/K3s, stop K3s, return data-dir/token/keys,
  return PVCs before Pods start, let Flux pull images by pins, check endpoints,
  HTTPS names, voice and music.

From scratch step by step: `REBUILD.md`. A disaster restore on spare hardware
has not been done yet.

## Limits

- One node, no HA control plane, no distributed storage.
- The dead-man switch (`solutions/heartbeat`) only reports that alerts do not
  arrive (Alertmanager is silent or cannot deliver to the app chat), not why.
- No full latency instrumentation of the voice pipeline.
