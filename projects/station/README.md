# projects/station

The physical speaker: Pulsar, ADB/SSH access, the OTA/ADB fortress, the egress
guard, the BLE gateway and provisioning. HA config, Music Assistant, TTS, STT
and assistants live in `projects/home-assistant`.

```text
pulsar/          Rust Pulsar (AGPL-3.0), with radio/ and installer/; profile in pulsar/RICARDO.md
ble-gateway/     BLE provisioning gateway (Rust, Bazel)
manifest.yaml    expected software on the speaker, paths and versions for the audit
configs/         applied protection, diagnostics, wake word profiles
scripts/         on-speaker operations: egress guard, fortress rollback, network diagnostics
tools/           station-audit, voice-recorder, wakeword-personalize, quasar-root-kit
observability/   Grafana dashboards for the speaker
e2e/             read-only live checks
```

- Software inventory, OTA/ADB fortress, provisioning:
  [`docs/STATION-SOFTWARE.md`](../../docs/STATION-SOFTWARE.md). Compare with the
  live speaker using `mise run station:audit` (read-only over SSH).
- Wake word: [`docs/WAKE-WORD.md`](../../docs/WAKE-WORD.md).
- Installed version: `docs/STATE.md`; open work: `docs/PENDING.md`.

## Pulsar release and rollback

PR CI builds both architectures and publishes nothing. A merge into `develop`
builds again and publishes `ghcr.io/proflyder/pulsar-firmware:<version>` and
`:latest` with provenance (`deploy-home.yml`). `platform/ci/version.mjs`
computes the version; `VERSION` holds only major.minor. `station-updater` in
K3s installs the release through the HA updater
(`projects/home/kubernetes/station-updater`). No GitHub Releases or tags.
Procedure: `docs/OPERATIONS.md` and the "Releases and deploy" section of
`pulsar/RICARDO.md`. Rollback happens only on the speaker (`pulsar.prev` +
`ctl.sh reload`).

## Scripts

- `scripts/station-egress-guard.sh` allows only loopback, LAN, link-local,
  multicast/broadcast, DHCP and optionally NTP/HTTPS for the updater; all other
  egress is dropped. INPUT (ADB/SSH) is untouched. Remove it with
  `/data/quasar/egress-guard-off.sh`; `station-egress-guard-watchdog.sh` removes
  the guard if nobody confirms it within 180 s. Tests:
  `scripts/test_egress_guard.py`.
- `scripts/restore-ota-fortress.sh` rolls the fortress back (reboots).
- `scripts/test_station_boot.py` runs the boot, keeper and repair scripts in a
  temporary tree.

## Network loss diagnostics

Read-only collector and known facts: [scripts/NETWORK-DIAGNOSTIC.md](scripts/NETWORK-DIAGNOSTIC.md).

## configs/

Snapshots of what is applied on the speaker, not a live service.

| What | Where |
|---|---|
| OTA/ADB/egress protection applied on the speaker | `station-applied/` |
| Root/ADB helper | `station-applied/activate_adb.sh` |
| OTA no-op and rootkeeper | `station-applied/device_ota_update.sh`, `rootkeeper.sh` |
| Yandex and telemetry block | `station-applied/yandex-block.sh`, `hosts`, `unbound.conf` |
| Boot hooks | `station-applied/onboot.sh`, `launch.json`, `ota_script.pub` |
| SSH init copied from the device | `station-applied/S99dropbear` |
| Firmware dump, mDNS lookup, ADB diagnostics | `dump-station.sh`, `find-station.sh`, `inspect-adb-activation.sh` |
| Wake word profiles: `personal` is the active one (`deploy.py` default), `vNN` are rollback targets | `wakeword-*.json` |

Private env files (`*.env`, not in Git) are symlinks to
`local-data/local/projects/station/configs/`. Recovery: `docs/REBUILD.md`.

## tools/

| Tool | Purpose | Docs |
|---|---|---|
| `station-audit` | read-only comparison of the speaker with `manifest.yaml` (`mise run station:audit`); offline tests in `test_station_audit.py` | [`docs/STATION-SOFTWARE.md`](../../docs/STATION-SOFTWARE.md) |
| `voice-recorder/` | temporary web console on the Mac that records the speaker microphones for the wake word dataset | [README](tools/voice-recorder/README.md) |
| `wakeword-personalize/` | labelling, training from scratch, wake event collection, comparison and model-only deploy; only `deploy.py` changes the speaker | [README](tools/wakeword-personalize/README.md) |
| `quasar-root-kit/` | root, fortress and OTA block through a local HTTPS proxy (Lite 2, Midi, Lite 1); `--ota-off`/`--fortress` and the `/data/quasar/activate_adb_*` markers match the current firmware | [README](tools/quasar-root-kit/README.md) |
