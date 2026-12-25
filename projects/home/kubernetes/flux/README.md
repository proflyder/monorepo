# Flux — pull-based GitOps for home infrastructure

Flux (`v2.10.0`: `source-controller`, `kustomize-controller`,
`helm-controller` from the bootstrap bundle, plus `image-reflector-controller`,
`image-automation-controller` and `notification-controller` applied by Flux
itself from `image-automation/`) runs in `flux-system` and reconciles the home K3s cluster
from `github.com/proflyder/monorepo` (`develop`) with a read-only deploy key.
CI never gets cluster credentials. `gotk-components.yaml` is the pinned
`flux install --export` output; local changes are only the resource-limit
patches in `patches/`.

## What Flux owns

| Kustomization | Path |
|---|---|
| `platform` (umbrella, `wait: true`) | `flux/cluster/platform` |
| `platform-external-secrets` | `external-secrets` |
| `platform-cert-manager` | `ingress/cert-manager` |
| `platform-traefik` | `ingress/traefik` |
| `platform-routes` | `ingress/routes` |
| `observability` / `observability-rules` | `observability`, `observability/rules` |
| `vaultwarden` | `vaultwarden` |
| `nexus` / `nexus-provision` | `nexus/manifests`, `nexus/provision` |
| `pve-exporter` | `pve-exporter/manifests` |
| `home-app-pins` | `./pins` of branch `deploy/home-apps` |
| `flux-image-automation` / `flux-image-policies` | `flux/image-automation`, `flux/image-automation/policies` |
| `app-wakegrant`, `app-intercom`, `app-phone-push`, `app-secrets-gateway`, `app-currency-bot`, `app-mcp-gateway` | `<unit>/manifests` |
| `app-ha-executors` | `scheduler/manifests` (scheduler + ha-bridge + ha-control + ha-scenario) |
| `app-agent-hub` | `agent-hub/manifests`; suspended until the relay is switched on |
| `app-ha-config-sync` | `ha-config-sync/manifests` |
| `app-station-updater` | `station-updater`; also depends on `flux-image-policies` |
| `app-voice-runtime` | `projects/home-assistant/deploy/flux` (`HelmRelease/runtime`: STT/TTS, voice-proxy, health exporter) |
| `app-agent-host-work` | `projects/home/kubernetes/agent-host/work` (`HelmRelease/agent-host-work`, `AGENT_HOST_INSTANCE=work`) |
| `app-agent-host-personal` | `projects/home/kubernetes/agent-host/personal`; `dependsOn: app-voice-runtime` (see below) |

Paths are relative to `projects/home/kubernetes/` unless absolute. Order:
`platform-external-secrets -> platform-cert-manager -> platform-traefik ->
platform-routes`, all wrapped by `platform`; everything else
`dependsOn: platform` except `nexus`, which must not wait for it, and
`nexus-provision`, which waits for `nexus`.

Still manual, on purpose: OpenBao (source of every Secret, must recover
without GitOps), host firewalls (`management-firewall/`, `voice-firewall/`),
Cloudflare DNS records (`cloudflare_dns.py`).
`external-secrets/deploy.sh` remains an emergency admin tool only.

## Application images (pins branch)

Manifests live in `develop`; image digests live in the orphan machine branch
`deploy/home-apps` (DECISIONS 54, 55, 76), file `pins/home-app-images.yaml`
(`ConfigMap/home-app-images` in `flux-system`). Every app Kustomization
substitutes its `*_IMAGE` key and `BUILD_ID` through
`postBuild.substituteFrom`; Flux reads the branch via `GitRepository/flux-pins`
(read-only key). `develop` is never written by CI or Flux.

Release flow:

1. Merge → `deploy-home` job `images` (`_unit.yml`, `publish: true`) builds
   the affected images and pushes them as `1.0.<N>` with provenance,
   N = `git rev-list --count --first-parent develop`.
2. `image-reflector-controller` scans `ImageRepository/<image>` (10m) and
   `ImagePolicy/<image>` picks the highest `1.0.N` with its digest
   (`digestReflectionPolicy: Always`, so a rebuild under the same tag is seen).
3. `ImageUpdateAutomation/home-app-pins` checks out `deploy/home-apps` through
   `GitRepository/flux-pins-write` (key `flux-pins-write`), rewrites the values
   that carry a setter marker and pushes a commit to the same branch.
4. `home-app-pins` and the app Kustomizations apply it.

All of it lives in `image-automation/` (controllers from the v2.10.0
`install.yaml`, RBAC, NetworkPolicy, ExternalSecrets; Kustomization
`flux-image-automation`) and `image-automation/policies/` (repositories,
policies, automation, Receiver, route; Kustomization `flux-image-policies`).
`cloudflared` is not CI-built and stays a `versions.sh` literal; `BUILD_ID`
has no setter and stays as last written.

### Setter markers

The pins file is not in `develop`, so the markers are written once into
`deploy/home-apps` by hand. Each image line gets the policy marker:

```yaml
data:
  SCHEDULER_IMAGE: "ghcr.io/proflyder/scheduler@sha256:..." # {"$imagepolicy": "flux-system:scheduler"}
```

The ImagePolicy name equals the image name; the key is
`<IMAGE>_IMAGE` upper-cased with `-` → `_`. Lines without a CI-built image
(`BUILD_ID`) get no marker. The first automation run replaces each value with
`ghcr.io/proflyder/<image>:1.0.N@sha256:...`.

### Deploy now

`Receiver/deploy-now` (type `generic`) reconciles every `ImageRepository`
labelled `proflyder.dev/image-set: home-apps`, the automation, both pins
`GitRepository` objects and `flux-system` (`develop`). Its path is
`/hook/<sha256(token + "deploy-now" + "flux-system")>`, published by
`IngressRoute/flux-receiver` on the Nexus hosts (`POST` only, rate limited).
The full URL is the repository secret `FLUX_RECEIVER_URL` (read it from
`status.webhookPath` of the Receiver). Ways to trigger:

- job `notify-flux`: in `deploy-home` after every merge, config-only ones
  included, once its builds end; in `deploy-services` after a publish (a missing secret or failed call is a warning only);
- `gh workflow run deploy-now.yml [-f unit=<id>]` (fails if the call fails;
  `unit` is only checked, every repository is rescanned);
- `curl -fsS -X POST "$FLUX_RECEIVER_URL"`.

## Rollback

The normal rollback is a revert commit in `develop` through a PR: the merge
publishes a new version with the old code and Flux installs it. Never
`kubectl rollout undo`.

Emergency, when there is no time for a build: pin the old digest by hand. Suspend
the image automation first, otherwise it writes the newest tag back within 10
minutes.

```bash
mise run kubectl -- -n flux-system patch imageupdateautomation/home-app-pins \
  --type=merge -p '{"spec":{"suspend":true}}'
git fetch origin deploy/home-apps
git log --oneline origin/deploy/home-apps -- pins/home-app-images.yaml
```

Revert the commit that changed the image on `deploy/home-apps` and push it; Flux
applies it within 1-2 minutes. While the automation is suspended no app gets a new
image. Merge the revert in `develop`, wait until its image is published and its
`ImagePolicy` shows the new tag, then resume with the same command and
`"suspend":false`.

The same patch on `kustomization/<name>` freezes one unit (drills, manual work
on its objects). A frozen unit does not take pins, so do not freeze it to roll it
back. Suspension is not a steady state. The `flux` CLI is not installed; where a
README says `flux suspend` or `flux resume`, it means this patch.

Do not delete a Kustomization: `prune: true` would remove the workload; app PVCs
carry `kustomize.toolkit.fluxcd.io/prune: disabled` for that reason.
For the voice runtime, `HelmRelease/runtime` remediation rolls back a failed
upgrade or smoke hook.

`app-agent-host-personal` depends on `app-voice-runtime`. The voice-proxy Pod
binds host port 8643 and becomes ready only after the previous holder of that
port is gone, so a change that moves a workload out of the runtime release
finishes before the personal instance reconciles. That ordering keeps a single
Telegram poller on the personal bot token.

## Private values

Secrets are materialised from OpenBao by `external-secrets.yaml` (bootstrap
bundle, `deletionPolicy: Retain`); paths and procedures are in
`docs/SECRETS.md`.

`secret/k8s/flux-system/settings` → Secret `flux-settings`, substituted into
platform Kustomizations:

| Key | Used by |
|---|---|
| `NEXUS_HOST` | Nexus IngressRoute |
| `NEXUS_PUBLIC_HOST` | public Nexus route (Cloudflare Tunnel) |
| `NODE_LAN_IP` | Flux NetworkPolicy, Vaultwarden ingress |
| `HOME_DOMAIN` | wildcard certificate, `*.home` routes, Grafana root URL, Vaultwarden domain |
| `LAN_CIDR` | `home-allowlist` Middleware, intercom/Vaultwarden ingress |
| `HAOS_ADDRESS` | `home-assistant-external` EndpointSlice |
| `PVE_NODE_TARGET` | `pve-node` scrape target (`host:9100`) |

Other paths: `secret/k8s/flux-system/git-deploy-key` (`identity`,
`known_hosts`), `secret/k8s/flux-system/git-deploy-key-write` (same fields,
write deploy key for the image automation only),
`secret/k8s/flux-system/receiver-token` (field `token`), `secret/k8s/flux-system/app-settings` → `flux-app-settings`
(NodePorts, `HA_URL`, LAN addresses, station scrape target for app
Kustomizations), `secret/k8s/flux-system/runtime-values` (field `values`) →
`runtime-values` for `HelmRelease/runtime`.

## First bootstrap (owner)

Prerequisites: OpenBao running with the `external-secrets` Kubernetes-auth
role; ESO and `ClusterSecretStore/openbao` already installed (chicken-and-egg:
install once with Helm from `external-secrets/values/external-secrets.yaml`
and the digest from `versions.sh`; Flux adopts it afterwards).

1. Generate an ed25519 deploy key and `ssh-keyscan -t ed25519 github.com`,
   check the fingerprint, add the public key as a read-only GitHub deploy key,
   write private key + `known_hosts` to `git-deploy-key` (GET → merge → POST
   with `options.cas`, temp file `0600`, removed afterwards).
2. Fill `secret/k8s/flux-system/settings` with the keys above.
3. `mise run admin:flux-bootstrap` — applies toolkit and ExternalSecrets,
   waits for the Secrets, applies `sync.yaml`, requests a reconcile.
   Idempotent, prints no secrets.

## Constraints

- HelmReleases set `releaseName` and `storageNamespace` explicitly; otherwise
  helm-controller stores releases in `flux-system` as `<ns>-<name>` and
  duplicates instead of adopting live releases. Values come from generated
  ConfigMaps of `values/*.yaml`; chart versions are checked against
  `versions.sh` by the tests.
- `install/upgrade.remediation.retries: 0`, drift detection off: a failed
  platform upgrade stops for a human, no automatic uninstall.
- `upgrade.crds: CreateReplace` only for cert-manager.
- PVC protection: Grafana PVC `helm.sh/resource-policy: keep`; Vaultwarden PVC
  also `prune: disabled`; Prometheus/Alertmanager/Loki PVCs come from
  StatefulSets with `Retain`.
- `flux-system-chart-egress` allows HTTPS to `0.0.0.0/0` except private
  ranges for `source-controller` only (chart CDNs change addresses).
- Delivery alerts (`FluxKustomizationNotReady`, `HelmReleaseNotReady`,
  `PinsStale`) read `gotk_resource_info` built by kube-state-metrics
  `customResourceState`: Flux controllers do not export readiness metrics.
- Manual `kubectl apply` on Flux-owned objects is reverted on reconcile.

## Day-to-day

```bash
mise run kubectl -- get kustomizations,helmreleases,gitrepositories -A
mise run kubectl -- -n flux-system annotate kustomization flux-system \
  reconcile.fluxcd.io/requestedAt="$(date +%s)" --overwrite
```

Freeze one Kustomization: see "Rollback".

New service: Kustomize directory without secret values (`${PLACEHOLDER}` +
key in `flux-settings`/`flux-app-settings`), Kustomization CR under
`cluster/` with `dependsOn`, listed in `cluster/kustomization.yaml`, static
tests next to it.

## Tests

`mise run test flux-deploy` (or `python3 -m unittest
projects/home/kubernetes/flux/test_flux.py`) renders every Kustomization with
`kubectl kustomize` and checks controllers, limits, NetworkPolicy, image pins,
release adoption, dependency chain, ExternalSecret paths and absence of
committed secrets.

`PostBuildVariables` renders every Kustomization with `postBuild` without a
cluster and fails on any `${VAR}` that its `substitute`/`substituteFrom` does not provide: Flux
substitutes in strict mode, so a literal like `${KEY}` in a JSON generator
file breaks the whole Kustomization. `$${VAR}` (escape) and `${VAR:=default}`
are allowed. Keys of `flux-app-settings` live only in OpenBao, so they are
listed in `APP_SETTINGS` in `test_flux.py`; a new key goes there and into
OpenBao together.
