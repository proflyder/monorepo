# station-updater

Installs the newest published Pulsar release on the station through Home
Assistant, from inside K3s. Replaces the GitHub `deploy-station` job (VPN,
OpenBao OIDC, Environment `Station` approval); DECISIONS 77.

## How it works

- Flux `ImageRepository/pulsar-firmware` + `ImagePolicy/pulsar-firmware`
  (`flux/image-automation/policies/images.yaml`) track the highest
  `vX.Y.Z` tag of `ghcr.io/proflyder/pulsar-firmware`.
- Every 30 s the updater reads `status.latestRef.tag` of the policy and the HA
  update entity. If the policy tag is newer than `installed_version` it calls
  `homeassistant.update_entity` until HA offers the tag, `update.install`,
  waits for `installed_version == tag`, watches 90 s of stability and writes
  the motion allow list. It never downgrades.
- Rollback is the station's own `supervise.sh` (`pulsar.prev`). When the
  station rolls back or stays unavailable, the version is marked failed and not
  retried until the HA button is pressed or the pod restarts.

## Triggers

- automatic: Flux scans every 10 min; `notify-flux` after a merge or a rebuild
  calls Receiver `deploy-now`, which rescans `pulsar-firmware` at once;
- `gh workflow run deploy-now.yml` or `curl -fsS -X POST "$FLUX_RECEIVER_URL"`;
- HA button `input_button.station_firmware_update`: the updater sees the new
  press timestamp, clears failed versions and requests a scan.

## Settings

| Source | Value |
|---|---|
| `secret/k8s/home-assistant/station-updater` | `ha_token`, `entity_id` (HA update entity), `motion_allow` |
| `flux-app-settings` | `HAOS_IP` (HA URL `http://<HAOS_IP>:8123`) |
| `flux-settings` | `NODE_LAN_IP` (K3s API egress) |
| `versions.sh` | `STATION_UPDATER_BASE_IMAGE` |

RBAC: `Role/station-updater` in `flux-system` allows only `get` on
`imagepolicies/pulsar-firmware` and `get`/`patch` on
`imagerepositories/pulsar-firmware`. No inbound traffic.

## Notes to the code

- Stdlib only; the code is mounted from a hashed ConfigMap, so a change to
  `station_updater.py` rolls the pod.
- `projects/station/pulsar/tools/ha_firmware_deploy.py` stays as the manual
  operator tool; the updater carries its own copy of the HA sequence so that a
  change here does not release Pulsar.
- Logs are JSON lines; `tick` is logged only when the outcome changes.

## Tests

`mise run test station-updater`: decision and version logic, the install flow
against a fake HA and Kubernetes, the device rollback path, the HA button, and
the rendered manifests.
