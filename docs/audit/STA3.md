# STA3. Station UI, updates, deploy, tools

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths starting with `P/` are under `projects/station/pulsar/`, paths starting with `G/` are under `projects/station/ble-gateway/crates/ble-gateway/src/`.

## STA3-01. Pulsar firmware cannot be republished: `--replace` is ignored, and a half-finished publish cannot be rerun

- P2, bug, size S
- Where: `P/publish-oci.sh:138`, `P/publish-oci.sh:147`, `.github/workflows/_native-publish.yml:112`, `.github/workflows/deploy-services.yml:191`
- Problem: The workflow passes `--version` and optionally `--replace`. The `--version` branch never looks at the replace flag and exits when the tag exists, so "Rebuild and deploy services" with `replace_artifacts` always fails for `pulsar`. `docs/OPERATIONS.md` names that as the only fix for a broken published tag. If the push succeeds but `oras tag latest` or the attestation fails, a job rerun stops at the same check and `latest` keeps pointing at the old release until the next version.
- Fix: Honour the flag in the version branch. On an existing tag with the same `SHA256SUMS`, skip the push but still move `latest` and return the digest. Delete the `--tag` branch (lines 109-133), which no caller uses. S

## STA3-02. BLE Wi-Fi recovery can advertise without a GATT service

- P2, bug, size M
- Where: `G/gatt.rs:390`, `G/gatt.rs:298`, `G/gatt.rs:317`
- Problem: `export_gatt` stores `status = Some(...)` before `register_application(...).await?`. If BlueZ rejects or times out that call, the next `enable()` sees `Some`, skips the export, registers only the advertisement and sets `advertising = true`. The phone then finds the station but no Wi-Fi service, until something calls `disable()`. `disable()` does not repair the first failure either, because it returns early while `advertising` is false.
- Evidence: confirmed by reading `enable`, `export_gatt`, `disable` and `unregister_gatt`; the failure was not reproduced on BlueZ. A `bluetoothd` restart probably gives a similar state, since `advertising` stays true and nothing registers again (`plausible`).
- Fix: Store `status` only after registration succeeds, remove the exported objects on error, and reset the state when the `org.bluez` name owner changes. M

## STA3-03. Four mute presses and the HA Bluetooth intents drive two Bluetooth managers

- P2, design, size M
- Where: `G/button.rs:188`, `G/bluetooth.rs:98`, `G/bluetooth.rs:216`, `G/gateway.rs:46`, `P/satellite/crates/pulsar-hw/src/input.rs:461`, `P/README.md:402`, `projects/home-assistant/ha-voice/intent_scripts.yaml:98`
- Problem: Pulsar opens its two-minute pairing window on four quick mute presses, and the gateway toggles its own classic Bluetooth mode on the same gesture. The gateway starts `S53bluealsa-aplay`, the stock player Pulsar stops when it takes over Bluetooth output, and clears pairable and discoverable after 90 s, inside Pulsar's window. A second gesture makes the gateway disconnect every Bluetooth device. The HA intents "turn Bluetooth on/off" use the gateway path too.
- Evidence: both handlers and their timings are confirmed in code. The conflict on the device is `plausible`: it needs a live check with both programs reading the button.
- Fix: Make Pulsar the only owner of classic Bluetooth. Remove `ClassicBluetooth`, `Decision(4)` and `/bluetooth/*` from the gateway, and point the HA intents at the Pulsar switch. M

## STA3-04. `station-root.sh --fortress` replaces the applied keeper with an older one

- P2, bug, size M
- Where: `projects/station/tools/quasar-root-kit/station-root.sh:732`, `projects/station/configs/station-applied/rootkeeper.sh:6`, `projects/station/README.md:76`
- Problem: The option always overwrites `/data/quasar/rootkeeper.sh` with an embedded "keeper v3". That version does not restart `ble-gateway` and does not reapply `yandex-block.sh` and `egress-guard.sh`, which the applied keeper does every minute. The station README says these options match the current firmware, so running one as a repair silently removes supervision of the recovery channel and the egress guard.
- Fix: Push the files from `configs/station-applied/` instead of embedded copies. M

## STA3-05. Fortress checks report "off" for the files that are applied

- P2, bug, size S
- Where: `projects/station/scripts/station-status.sh:25`, `projects/station/scripts/station-status.sh:26`, `projects/station/tools/quasar-root-kit/station-root.sh:699`, `projects/station/tools/quasar-root-kit/station-root.sh:880`, `projects/station/tools/quasar-root-kit/station-root.sh:954`, `projects/station/configs/station-applied/device_ota_update.sh:3`, `projects/station/configs/station-applied/activate_adb.sh:4`
- Problem: The checks search for the word `FORTRESS` in the first two or three lines. It used to be in a header comment. The comments are gone, and the word is now on line 3 of the OTA script and line 4 of the ADB wrapper. A protected speaker is reported as `ORIGINAL` or "off", which invites the operator to run the repair from STA3-04.
- Fix: Compare the hash with the file in `station-applied/`, as `station-audit` does. S

## STA3-06. `deconz_read.py` crashes on every start

- P2, bug, size S
- Where: `P/tools/deconz_read.py:79`, `P/docs/stations.md:41`, `P/docs/stations.md:52`
- Problem: `main` calls `__doc__.splitlines()`, but the file has no docstring, so it raises `AttributeError` before parsing arguments. `stations.md` requires this script as the only allowed way to read deCONZ during a Zigbee check. Thirteen other station tools pass `description=__doc__`, which is harmless but leaves their `--help` without a description.
- Fix: Use a literal description here and in the other tools; add a `--help` smoke test for each script. S

## STA3-08. The installer copies wake word models without their thresholds

- P3, bug, size S
- Where: `P/installer/src/deploy.rs:436`, `P/satellite/crates/pulsar-wake-events/src/contract.rs:321`
- Problem: Only `*.tflite` files are copied. Pulsar reads the cutoff and window from `<stem>.json` and falls back to 0.9/10 without a message to the installer user. A model tuned for other values (the active profile uses 0.88/8) runs with the defaults on a new speaker, or with the manifest of the previous model on an old one.
- Fix: Copy the model and its manifest as a pair, and fail if the manifest is missing. S

## STA3-09. Model deploy checks a recorder lock that nobody creates

- P3, bug, size S
- Where: `projects/station/tools/wakeword-personalize/deploy.py:57`, `projects/station/tools/wakeword-personalize/deploy.py:75`, `projects/station/tools/voice-recorder/session.sh:8`
- Problem: `deploy.py` tests `/tmp/ricardo-voice-recorder.lock`; the recorder creates `/tmp/voice-recorder.lock`. The first check is partly covered by `pidof pulsar`, which fails while the recorder keeps Pulsar stopped. The second check has no such cover: a recording that starts between them is not seen, and the deploy replaces the model and runs `ctl.sh reload` during the recording.
- Fix: Use the recorder's path in both places and cover it with a test that reads the path from `session.sh`. S

## STA3-10. A failed Wi-Fi configuration leaves the other saved networks disabled

- P3, bug, size S
- Where: `G/wifi.rs:330`, `G/wifi.rs:344`, `G/wifi.rs:394`
- Problem: `rollback` calls `SELECT_NETWORK` for the old network, which disables all others in `wpa_supplicant`. The timeout path then calls `re_enable(&prior)`; the configure-error path does not. After, say, a rejected PSK, the station will not fall back to its other known networks until `wpa_supplicant` reloads its configuration.
- Fix: Move `re_enable` into `rollback` and test both paths. S

## STA3-11. The fortress rollback probably kills its own shell and may find no originals

- P3, bug, size S
- Where: `projects/station/scripts/restore-ota-fortress.sh:24`, `projects/station/scripts/restore-ota-fortress.sh:27`, `projects/station/tools/quasar-root-kit/station-root.sh:996`, `docs/STATION-SOFTWARE.md:87`
- Problem: `pkill -f rootkeeper.sh` runs inside an `adb shell` script whose own command line contains `rootkeeper.sh`. If it matches itself, the following `rm`, `sync` and read-only remount do not run; `set -e` then stops the script before the reboot, or, if the old `adbd` returns no exit status, it reboots and prints "restored" with the keeper still there. The script reads `.orig` files from `/system/vendor/quasar`, while the documentation puts the originals in `/data/opt/backup`; a missing file only prints "no ... .orig".
- Evidence: `plausible`. Needs a run on the device's shell and a listing of both directories. The path mismatch is confirmed between the script and the document.
- Fix: Stop the keeper by a PID file or a `[r]ootkeeper.sh` pattern, fail when an original is missing, and use one backup location. S

## STA3-12. Release documentation describes a pipeline that no longer exists

- P3, docs, size M
- Where: `P/RICARDO.md:214`, `P/AGENTS.md:109`, `P/README.md:604`, `P/README.md:656`, `P/docs/development.md:87`, `P/.agents/skills/release/SKILL.md:39`, `P/.agents/skills/crash-decode/SKILL.md:21`
- Problem: These files say a PR publishes `tree-<hash>`, a merge promotes that digest without building, and a `Station` approval deploys it. Under decisions 77 and 79 the merge builds and publishes, and `station-updater` installs without approval. `_station-deploy.yml` does not exist. `crash-decode` sends the reader to a release asset, but `.debug` files are workflow artifacts.
- Fix: Keep one description in `docs/OPERATIONS.md` and link to it from the others. M

## STA3-14. Tool READMEs give instructions that do not work

- P3, docs, size S
- Where: `projects/station/tools/voice-recorder/README.md:59`, `projects/station/tools/voice-recorder/server.py:83`, `projects/station/tools/wakeword-personalize/README.md:321`, `projects/station/tools/wakeword-personalize/README.md:324`, `docs/WAKE-WORD.md:40`, `projects/station/tools/wakeword-personalize/deploy.py:60`, `projects/station/ble-gateway/README.md:199`, `projects/station/ble-gateway/README.md:213`
- Problem: The recorder README asks for a table row labelled `SSH password`, but the parser accepts only the Russian label, so the password fallback always fails. The wake word README says local endpointing must be re-enabled after a deploy, but the `local_endpointing=` key survives it, and it names a log directory the script does not use. The gateway README links to a section with another title and names `onboot.sh` in `/data/quasar`; the file is in `/system/vendor/quasar`.
- Fix: Correct the statements; rename the recorder field to an English label in both places. S

## STA3-15. Two documents name v28 as the running wake word model

- P3, docs, size S
- Where: `P/RICARDO.md:44`, `P/satellite/wakewords/README.md:8`, `docs/WAKE-WORD.md:9`
- Problem: Both say the station runs v28. `WAKE-WORD.md` says v32 has been active since 2026-12-18.
- Fix: Remove the version from both files and link to `WAKE-WORD.md`. S

## STA3-16. Leftover files and duplicated deploy logic

- P3, dead-code, size M
- Where: `P/satellite/deploy/dist.sh`, `P/tools/ha_firmware_deploy.py`, `projects/home/kubernetes/station-updater/station_updater.py`
- Problem: `dist.sh` has no caller or mention anywhere in the repository. `ha_firmware_deploy.py` (about 490 lines) implements the same HA install, wait and allow-list logic as `station_updater.py`. It is documented as the manual fallback, so every change to the update contract has to be made twice.
- Fix: Delete `dist.sh`. Give `station_updater.py` a one-shot mode and delete the second implementation. M

## STA3-17. The pairing sound script and its test can never run from a clean checkout

- P3, tests, size S
- Where: `projects/station/scripts/station-pairing-sound.py:9`, `projects/station/scripts/test_station_pairing_sound.py:13`, `platform/quality/run-tests.sh:45`, `resources/README.md:20`
- Problem: The script imports `pairing` from `projects/station/resources/quasar-connect-bot`, while `resources/README.md` places that checkout in the root `resources/`. Following the README gives an import error. In CI the checkout is absent, so the test is always skipped and the station README still offers the script as usable.
- Fix: Use the root `resources/` path everywhere, and generate the sound from code in the repository, or delete the script and test. S

## STA3-18. Boot and restart scripts can leave a recovery service down or start it twice

- P3, bug, size S
- Where: `projects/station/ble-gateway/station/start.sh:12`, `projects/station/ble-gateway/station/start.sh:23`, `projects/station/configs/station-applied/onboot.sh:60`
- Problem: `start.sh` exits if any process has the PID from the PID file. If the gateway died and its PID was reused, the keeper's restart does nothing for as long as that process lives. The log is rotated only at start, and the `.out` file never. The keeper line in `onboot.sh` is outside the `if`, so `onboot.sh stop` starts another keeper, which has no lock.
- Fix: Drop the PID file check and rely on the `pidof` check below it, rotate both files from the keeper, move the keeper line into the `start` branch. S

## STA3-19. `yandex-block.sh` writes a `chrony.conf` that the audit reports as drift

- P3, design, size S
- Where: `projects/station/configs/station-applied/yandex-block.sh:60`, `projects/station/configs/station-applied/chrony.conf:1`, `projects/station/manifest.yaml:270`
- Problem: The script embeds its own copy of the file with an extra comment line. When it repairs the stock configuration, the result differs from the reference file, and `station-audit` shows a drift that is not real.
- Fix: Keep one copy on the device and let the script copy it, as it already does for `launch.json`. S

## STA3-20. One slow client blocks the metrics endpoint

- P3, bug, size S
- Where: `P/satellite/crates/pulsar-metrics/src/http.rs:23`, `P/satellite/crates/pulsar-metrics/src/http.rs:42`
- Problem: A single thread handles one connection at a time, and the timeout applies to each read, not to the request. A client that sends one byte just under the timeout holds the endpoint until 8192 bytes have arrived. Scrapes fail meanwhile and `StationDown` can fire for a healthy station.
- Fix: Add a total deadline of a few seconds per request. S

## STA3-21. `dump-station.sh` targets a real-looking LAN address by default

- P3, bug, size S
- Where: `projects/station/configs/dump-station.sh:5`
- Problem: The default serial is a real-looking private address, while the other station scripts default to TEST-NET. Run without `SERIAL`, it can connect to an unrelated host. Its `adb` calls carry no `-s`, so the script fails or uses the wrong device when more than one is attached.
- Fix: Require the address, and pass `-s "$SERIAL"` in every call. S
