---
name: add-station-model
description: >-
  Adding a new Yandex station model to pulsar: read-only data collection from an unknown station, a preliminary `DeviceProfile` in `pulsar-model`, measurements, the installer, boot.sh, docs/hardware.md and docs/<model>.md. Keywords: new model, add station model, devicetree codename, hackalice wiki, alsa_abi_probe, frontend_probe, ww_offline, hw_probe, experimental profile.
---

# A new station model

Context: `docs/hardware.md` ("Models": the wiki and the model docs), the model docs `docs/<model>.md`,
`docs/architecture.md`, `docs/development.md`, "Install and station". Safety — `AGENTS.md`, "Station
safety".

## 0. The new model is unknown to the tools

`tools/station.sh` accepts only `midi|lite2|mini`, and the installer installs nothing on an unknown
model (`abis()` in `installer/src/probe.rs` returns an empty list). So:

- Collection and measurements are by hand: `adb -s <serial>` (always with the serial) or ssh to the
  station.
- Read-only; files only in `/tmp/pulsar-test/`, removed after the work.
- The Yandex stack is stopped with `/system/vendor/quasar/q stop` (restore with `q start`): only with
  the owner's consent and with a mandatory restore. `ctl.sh disable` is wrong here: it starts the
  Yandex stack instead, and on an unknown model pulsar is not installed.
- After adding the model, add its target by the `station-test` skill, "Admission", and work by it from
  there.

## 1. Data collection (read-only)

1. The model page on the wiki: https://hackalice.me/devices .
2. On the station: `uname -a`, `cat /proc/device-tree/model`, `cat /proc/device-tree/compatible`,
   `cat /proc/device-tree/amlogic-dt-id`, `cat /proc/mtd`, `cat /proc/cpuinfo`,
   `cat /proc/meminfo`, `df /tmp`, `ls /sys/bus/i2c/devices`,
   `cat /system/vendor/quasar/VERSION`, `deviceType` from `/system/vendor/quasar/quasar.cfg`.
3. Userland: the loaders `ls /lib/ld-linux-*`, the glibc version, `ls /etc/init.d`, `aplay -l`,
   `arecord -l`, `/etc/asound.conf` (including the dmix `ipc_key`), the VQE preset, the
   `spotter_models/` directory.
4. Peripherals: `/sys/class/leds`, `/dev/fb*`, `/proc/bus/input/devices`, the light sensor, the
   earcons.
5. Without a `DeviceProfile` only `alsa_abi_probe` works from the hardware tools (the alsa-lib ABI, no
   sound): `frontend_probe`, `ww_offline`, `hw_probe`, `player_probe`, `sendspin_probe` and
   `zigbee_probe` exit at once on an unknown model. The network `lan_probe`, `update_probe`,
   `api_selftest` do not detect the model and work. A raw capture recording:

   ```sh
   mkdir -p /tmp/pulsar-test && arecord -D <pcm> -f <format> -c <channels> -r <rate> \
     -d <seconds> /tmp/pulsar-test/capture.wav
   ```

   `<format>` is S16_LE or S32_LE; `<pcm>`, the format, channels and rate from
   `arecord -D <pcm> --dump-hw-params -d 1 /dev/null`, `/etc/asound.conf` and the "Audio" section of a
   neighbouring model's doc (`docs/<model>.md`). `ww_offline` reads only S16_LE; an S32_LE recording
   (as on the Mini) can only be saved before a `DeviceProfile`.

## 2. Code (the sites must match)

First a preliminary `DeviceProfile` from the step 1 data, then refine it with measurements (step 3).

- `satellite/crates/pulsar-model/src/profile.rs`: `static <NAME>: DeviceProfile`, a branch in
  `profile_from_compatible`; `detect_profile` (`detect.rs`) reads the devicetree.
- The profile test in `detect.rs` after `bergamot_is_mini3`; the volume-curve landmarks in
  `satellite/crates/pulsar-media/tests/mixer_golden.rs` (after `mini3_curve_landmarks`).
- `installer/src/probe.rs`: `model_name()`, `abis()`, `arch_of()`, `station_code()`; the tests in
  `src/probe.rs` and the fixtures `installer/testdata/probe.json`. When a second ABI in `abis()` is
  allowed — `docs/development.md`, "Install and station".
- The installer's special files (like `asound.conf` for `yandexmini` in `installer/src/deploy.rs`) —
  if the model needs its own.
- `satellite/deploy/boot.sh`: the `yandex,(...)` list in the `compatible` check.
- Without `yandex,*` in `compatible` a marker is needed after `mini_from_board_and_cfg` (`detect.rs`)
  and checks in `probe()` (`installer/src/deploy.rs`) and `boot.sh`.
- The "three sites" rule (`detect.rs` (`pulsar-model`), `installer/src/probe.rs`, `boot.sh`) is
  `docs/development.md`, "Install and station".
- The stock init script (`ls /etc/init.d`): `/etc/init.d/S99zpulsar` must sort after it
  (`installer/src/scripts.rs`); its record is in the boot chain, `docs/development.md`, "Install and
  station".
- The dmix key: if the model's playback dmix `ipc_key` (in the station's `/etc/asound.conf` or in the
  installer's own asound.conf) is not 1024 and not 2277, add it to `clear_dmix`
  (`satellite/deploy/supervise.sh`) and `cleanup` (`tools/station.sh`); otherwise a stuck lock will
  not clear (`docs/hardware.md`, "Stuck dmix lock").

## 3. Measurements

After step 2 build the tools:
`bazel build -c opt --platforms=//platform/bazel/zig:<arch>_linux
//projects/station/pulsar/satellite/crates/...` → `bazel-bin/.../crates/<crate>/<name>`
(`AGENTS.md`, "Build and checks"). Run by hand (step 0), with the stack stopped; sound and brightness
only with the owner's consent:

- `frontend_probe --record` — the microphone path, a raw recording;
- `ww_offline` — the spotter on a recording;
- `hw_probe` — the LEDs, clock, input, sensor.

The results go into the `DeviceProfile` and the documentation (step 4).

## 4. Documentation

- `docs/<model>.md` — a new model doc from the template below; the file name is a short model id, like
  its neighbours (`midi`, `lite2`, `mini2`, `mini3`, `mini`).
- `docs/hardware.md`, "Models": a pointer row — model, codename, data (the maintainer's station or a
  contributor and PR), a link to the wiki page, a link to the model doc.
- `docs/hardware.md`, "RAM and tmpfs": a model row (MiB, MemTotal / 1024; source — the wiki or a
  measurement).

The model-doc template (examples — `docs/mini3.md`, `docs/mini2.md`):

```markdown
# <Model> (`<codename>`)

<Data source: "The maintainer's station, data authoritative" or "Contributor data, not re-checked:
PR [#N](https://github.com/Morvex885/pulsar/pull/N) (<handle>)">. Hardware —
[wiki](https://hackalice.me/devices/<page>/); here only what it lacks
([AGENTS.md, "Documentation"](../../../AGENTS.md#documentation)).

<If several stations were surveyed: firmwares, matching SHA256 of libraries and configs.>

## Userland and storage
## Audio
## LEDs and clock
## Buttons and microphones
## Verified
## Not verified
```

- The sections are in this order and with these names (code and docs reference them); do not create a
  section with no facts, except "Not verified" on a contributor model.
- Only what the wiki page lacks: measurements (the capture channel layout, the VQE chunk, the
  pre-roll, the volume curve), specifics the code rests on, divergences from the wiki with a source,
  the verification status. Facts the wiki has are not restated (`AGENTS.md`, "Documentation").
- "Audio": capture (PCM, channels, rate, format, which channel is a microphone and which the
  reference), playback, volume, VQE (the preset, mics/references, the chunk), spotters, alsa-lib (the
  version, versioned or not).
- "Verified" — what exactly, on which firmware and by whom; "Not verified" — everything in the
  `DeviceProfile` that has not been through the hardware (the ring, clock, buttons, mute, pre-roll,
  install, autostart).
- The line above `static <NAME>: DeviceProfile` in `profile.rs` — not a comment: the model facts live
  only in the model doc, which the code references by name.

The rest:

- `README.md`: the model table in the header, "Requirements" (model and firmware), the "Models:
  specifics" section, the device-name list `yandex-<prefix>-xxxxxx` in "Install" and the other model
  enumerations (`grep -n '<neighbour model>' README.md`) — add the new model.
- `docs/development.md`, "Install and station" (the boot chain): the model's stock init script;
  `docs/hardware.md`, "Stuck dmix lock": the model's IPC keys.
- Text rules — `AGENTS.md`, "Documentation".

## 5. Verification

`bazel test //projects/station/pulsar/satellite/... //projects/station/pulsar/installer/...`. Then
find the other sites across the whole repository and check each (model lists, targets, keys):

```sh
git grep -n -i -e '<neighbour model>' -e '<its English form>' -e '<id, e.g. lite2>' -e '<codename>'
```

Then the `pre-publish-review` skill.
