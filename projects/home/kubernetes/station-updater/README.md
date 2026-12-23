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
  station rolls back, does not take the version or stays unavailable after an
  install, the version is marked failed and not retried until the HA button is
  pressed. A later successful install removes failed versions that are not newer.
- Only what Home Assistant reports about the station counts as a failure. If HA
  itself does not answer, does not offer the tag or does not take the motion
  allow list, the outcome is `unfinished` and the next tick goes on: with the
  stability watch and the allow list when the version is already installed, with
  a new install otherwise.
- The last press of the HA button is learned from the first real timestamp after
  a start; `unknown` and `unavailable` are ignored. The very first press of a new
  button therefore only sets the baseline.
- While the update entity is `unavailable` or `unknown` the tick is skipped
  (`station-unavailable`); nothing is installed or marked failed.
- The failed set lives in `ConfigMap/station-updater-state` (key `failed`,
  JSON list), so a pod restart does not re-flash a rolled-back release. Flux
  creates it once (`kustomize.toolkit.fluxcd.io/ssa: IfNotPresent`) and never
  resets it. The updater does not install anything until it has read it.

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
`imagerepositories/pulsar-firmware`; `Role/station-updater-state` in
`home-assistant` allows `get`/`patch` on `configmaps/station-updater-state`.
Inbound traffic: only `monitoring` to the metrics port 9120.

## Metrics

`:9120/metrics` (ServiceMonitor `station-updater`):
`station_updater_install_failed_total`, `station_updater_installed_total`,
`station_updater_failed_versions`, `station_updater_failed_version{tag}`,
`station_updater_station_unavailable`, `station_updater_last_outcome{outcome}`.
Alert `StationFirmwareInstallFailed` fires while the failed set is not empty,
`StationFirmwareInstallUnfinished` after 30 minutes of `unfinished`.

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
