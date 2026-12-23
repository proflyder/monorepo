# Speaker software: inventory, OTA/ADB fortress, Wi-Fi provisioning

The speaker (Yandex Station Midi) gets only Pulsar over OTA. Everything else
was installed by hand on top of the firmware and never updates by itself: BLE
gateway, dropbear, ADB/rootkeeper, egress guard, yandex-block, unbound/chrony
configs and the OTA fortress. The machine source of truth is
[`projects/station/manifest.yaml`](../projects/station/manifest.yaml): purpose,
source, path, launch, update channel and recovery role of every component.
Installed versions: `STATE.md` ("Station"); recovery: `REBUILD.md`.

## OTA boundary

| Path | Update | Installed by |
|---|---|---|
| `/data/pulsar/pulsar`, `boot.sh`, `supervise.sh`, `ctl.sh` | `ota` | CI, GHCR, HA updater, `pulsar-install` |
| BLE gateway, dropbear, ADB, rootkeeper, guard, block, configs, OTA fortress | `manual-rootfs` / `firmware` | by hand over SSH/ADB |

Changes in `/system/vendor/quasar` and `/etc` live on the read-only rootfs and
survive a reboot but not a factory reset; a factory reset wipes `/data`. OTA
deliberately leaves the protection and the emergency channels alone. A
component with `recovery: true` in the manifest is one without which you cannot
get back onto the device and fix the rest (SSH, BLE, ADB, root, OTA
protection).

Non-obvious:

- dropbear is the firmware's own `/usr/sbin/dropbear`, started by
  `/etc/init.d/S99dropbear` (copy in `projects/station/configs/station-applied/`).
  `projects/station/pulsar/ssh/` (`/data/dropbear`) is not used on this station;
  it exists only for `pulsar-install --ssh`.
- The manifest pins the BLE gateway by `deployed_sha256`: the version changes
  only when `Cargo.toml` does, so two different builds can report the same one.

## Audit: `station-audit`

[`projects/station/tools/station-audit`](../projects/station/tools/station-audit)
reads the manifest, opens one SSH connection and only reads (`sha256sum`,
`ls`, `--version`); it never prints file contents or secrets. Run it with
`mise run station:audit` (`--help` for options). Address: `--ip`, then
`STATION_IP`, then the station line in the private `secrets/NETWORK.md`. Key:
`~/.ssh/home-lab/station_ed25519`.

| Status | Meaning |
|---|---|
| `OK` | content, version or `deployed_sha256` matches |
| `DRIFT` | the file exists but sha256, version or `deployed_sha256` differs |
| `MISSING` | the expected path is absent |
| `EXTRA` | a `.bak`/`.prev`/`.new`/`.old` sits next to it, except `audit.extra_allow` (`pulsar.prev`, `ble-gateway.prev`) |

`compare: version` checks the version against `VERSION`/`Cargo.toml`; with
`deployed_sha256` set the hash is authoritative and the version is
informational. `normalize: ipv4` masks addresses: the repository has
`192.0.2.x`, the device the real LAN. Exit codes: `0` within threshold, `1` a
status from `--fail-on` (default `MISSING`), `2` manifest or SSH error. Not part
of `mise run check` (needs the live speaker).

## Updating the BLE gateway

1. Build:
   ```bash
   bazel build -c opt --platforms=//platform/bazel/zig:armhf_linux \
     --define=ble_gateway_git_rev=$(git rev-parse --short HEAD) \
     //projects/station/ble-gateway:ble-gateway
   bazel test //projects/station/ble-gateway/...
   ```
2. Copy the binary to `/data/quasar/ble-gateway/ble-gateway`, keeping the
   current one as `ble-gateway.prev`; `start.sh`/`stop.sh`/`status.sh` stay.
3. Trial start of the new binary:
   [`README.md`, "Dry-run"](../projects/station/ble-gateway/README.md#dry-run).
   Then provision on a test network.
4. Update `deployed_sha256` in `manifest.yaml`; `mise run station:audit` must
   show `0 DRIFT, 0 EXTRA`.
5. Rollback: stop the gateway, restore `ble-gateway.prev`, `start.sh`.

## OTA/ADB fortress

| Mechanism | What it does |
|---|---|
| `activate_adb.sh` | wrapper: `deactivate` is a no-op, `activate` is always `--network` |
| `/data/quasar/rootkeeper.sh` | checks `:5555` every 60 s and restarts adbd |
| `onboot.sh` | starts the keeper |
| `device_ota_update.sh` | no-op; deletes the update file, no reboot |
| `ota_script.pub` | dummy, OTA signatures fail |
| `launch.json` | the `updatesd` task is removed |

Applied files: `projects/station/configs/station-applied/`; originals on the
device: `/system/vendor/quasar/*.orig`. `/` is mounted `ro` after install.

Check: `mount | grep " / "` shows `ro`, `ps | grep updatesd` is empty,
`/system/vendor/quasar/ota_script.pub` is replaced, ADB and SSH come up after a
reboot.

Rollback: `projects/station/scripts/restore-ota-fortress.sh` (`--yes` for
scripts) restores the `.orig` files, removes the keeper and autostart, and
reboots. It changes nothing when one of the five originals is missing. ADB may then be off; the rig in `projects/station/tools/quasar-root-kit/`
turns it back on.

## Wi-Fi provisioning

The only way to set Wi-Fi without the Yandex app is the BLE gateway (UUIDs,
client, button, auto mode:
[`projects/station/ble-gateway/README.md`](../projects/station/ble-gateway/README.md)).
The egress guard allows the private LAN; public WAN and Yandex are closed. If
the new network fails the gateway restores the previous profile; if Wi-Fi is
lost after the Bluetooth window closes, the gateway stays as the emergency
channel. There is no QR/DPP provisioning. Network loss diagnostics:
`projects/station/scripts/NETWORK-DIAGNOSTIC.md`.

Acceptance: 3 presses, then SSID/PSK/token/commit gives `CONNECTED`; the
profile survives a reboot; a wrong SSID gives `ERROR:TIMEOUT` without losing the
old profile; without Wi-Fi BLE turns on by itself after 20 s; LAN/ADB/SSH work,
Yandex/WAN stay closed.

## Risks

- A factory reset wipes `/data` (keeper, root, SSH, guard, keys) and the
  protection is gone. There is no verified factory image for the Midi
  `cucumber` (`yandexmidi` is Station 2) and no saved raw boot/recovery; do not
  treat a factory reset as an unbrick.
- The OTA block does not protect recovery/factory.

## Monitoring

Dashboards, the `station` scrape job and alerts:
[`projects/station/observability/README.md`](../projects/station/observability/README.md).

Open stages: `PENDING.md`, "Station: install and drift protection".
