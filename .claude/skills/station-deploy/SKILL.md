---
name: station-deploy
description: Ships Pulsar, the wake word model or the BLE gateway to the speaker and rolls them back. Use when asked to release, install, update or roll back anything on the station, or when a Pulsar release did not reach the speaker. Not for merging the PR itself (use merge) or for HA config changes.
---

# Station deploy

Canonical procedures: [docs/OPERATIONS.md](../../../docs/OPERATIONS.md#station-and-pulsar),
[projects/station/pulsar/RICARDO.md](../../../projects/station/pulsar/RICARDO.md),
[docs/STATION-SOFTWARE.md](../../../docs/STATION-SOFTWARE.md). Current versions: `docs/STATE.md`.

Before touching the device: warn the owner about anything audible or visible (LED ring, clock text),
check the speaker is idle, and never change music, volume or alarms for a deploy.

## Pulsar

1. Release = merged PR touching `projects/station/pulsar/**` (use merge). Never edit `VERSION`
   patch, never tag. The merge publishes `pulsar-firmware:<version>`.
2. `station-updater` in K3s installs it through HA. To install now: HA button
   `input_button.station_firmware_update` or `gh workflow run deploy-now.yml`.
3. Check: HA update entity shows the version; updater log via `mise run kubectl -- -n home-assistant logs deploy/station-updater`.
4. Rollback: on the station only (`ctl.sh rollback` or the command `mise run rollback pulsar`
   prints); a broken release also gets a revert PR.

## Wake word model

Only `projects/station/tools/wakeword-personalize/deploy.py` changes it, through
`mise run secrets:exec -- -P station exec -- ...`; profiles in `projects/station/configs/`.

## BLE gateway

Manual copy per [docs/STATION-SOFTWARE.md](../../../docs/STATION-SOFTWARE.md#updating-the-ble-gateway),
then update `deployed_sha256` in `projects/station/manifest.yaml` and run `mise run station:audit`.
