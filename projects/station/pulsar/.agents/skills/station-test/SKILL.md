---
name: station-test
description: >-
  Testing pulsar on live Yandex stations (Midi, Lite 2, Mini) through tools/station.sh: lock, stopping the daemon, a test instance, probe tools, a live swap, cleanup. Keywords: station test, live station, lock, stop, test-start, swap, restore, cleanup, esphome_check, dmix, hardware probe.
---

# Testing on a live station

The rules are `docs/stations.md` (read it in full before the first action), the implementation is
`tools/station.sh` (commands in its usage), the prohibitions are `AGENTS.md`, "Station safety". Here
only the order of actions; conditions, numbers and thresholds are at the links.

## 1. Admission

- The SSH target comes from the environment or a local file — see `docs/stations.md`, the
  "Addresses" item. Without a target, do not go on. The work tag is `PULSAR_TAG`.
- `tools/station.sh` knows only `midi|lite2|mini`. For the Mini 2 and Mini 3 (the model is already
  supported) there is no target in it: first add it (the script itself, the target lists in this skill
  and the "Volume" item in `docs/stations.md`; the model's dmix key is `add-station-model`, step 2,
  "The dmix key"). For a model unknown to the installer, the `add-station-model` skill.
- Call: `PULSAR_TAG=<tag> tools/station.sh <midi|lite2|mini> <command>`. Start with `status` (changes
  nothing): who holds the lock, the station's mode.

## 2. Lock

- `lock <minutes>`: the term is real (`docs/stations.md`, the "Lock" item); for a live swap, at least
  the minimum from there.
- `break-lock` clears only an expired other lock or a broken grab without an `owner` (the conditions
  are in the script's `break-lock` command). Do not call it without an explicit user request.

## 3. Stopping the daemon

- Hardware tools and ESPHome API tests only after `stop` (`docs/stations.md`, the "Hardware tests"
  item). A `stop` refusal — the status and actions from that item, do not bypass.
- Network tests without the API (`lan_probe`, `update_probe get|check`, but not `install`) are allowed
  with the daemon running under the conditions in `docs/stations.md`, the "Network tests without the
  API" item.

## 4. A test instance

1. Build: `bazel build -c opt --platforms=//platform/bazel/zig:<arch>_linux //projects/station/pulsar/satellite:station_binary` → `bazel-bin/projects/station/pulsar/satellite/pulsar` (`AGENTS.md`, "Build and checks").
2. Sequence: `push bazel-bin/projects/station/pulsar/satellite/pulsar` → `stop` → `test-start` → test →
   `test-stop` → `start`.
3. Client: `tools/esphome_check.py --host <ip> --port 16053 <command>`; the commands (`dump`,
   `commands`, `voice-fake`, `announce`, `timer`, `set-key`, `scenario-*`) are in `--help` and the
   script docstring.
4. The test instance's log: `test-log [N]`; the daemon log: `log [N]`.
5. `test-start` puts the station's radio images into `/tmp/pulsar-test/` over the pushed ones; if the
   station has no image, the pushed one stays and the test instance flashes the radio with it itself,
   without confirmation. Do not push radio images for a test instance, and before `test-start` remove
   the one pushed for `zigbee_probe` (`zigbee-radio` skill) (`cleanup`, then `push` the binary again):
   a new radio build is checked only through `zigbee_probe`.

## 5. Probe tools

`bazel build -c opt --platforms=//platform/bazel/zig:<arch>_linux
//projects/station/pulsar/satellite/crates/...` → `bazel-bin/.../crates/<crate>/<name>`
(`AGENTS.md`, "Build and checks"); the list is `docs/architecture.md`, "Workspace". `push` the file
into `/tmp/pulsar-test/`, run with `ssh "$host" /tmp/pulsar-test/<name> …`, where `host` is the same
SSH target from the variable or file that `station.sh` uses. Tools with sound — step 6.

## 6. Sound

Only with the owner's consent, under the volume limit from `AGENTS.md`, "Station safety"; how to check
the volume on a model — `docs/stations.md`, the "Volume" item. A process killed during sound requires
`cleanup` (`docs/stations.md`, the "A process killed during audio" item).

## 7. A live swap (irreversible for the owner)

- `swap <binary>` only after an explicit user confirmation in this session and under a lock of the
  needed term.
- `stop` and `swap` do `killall pulsar`, that is they kill the test instance too: before `swap`,
  `test-stop`.
- The conditions for the Midi in the `pulsar-coordinator` role are `docs/stations.md`, the "Live swap"
  item. Not met — do not swap, put the item in the owner's checklist.
- Watch `log [N]`, then `restore`, mandatory.

## 8. Finishing

The order and conditions are `docs/stations.md`, the "Lock" item. Tell the user the result and that
the station is returned to the owner.
