---
name: zigbee-radio
description: >-
  Building and flashing the Station Midi Zigbee radio (Telink B91), reading through zigbee_probe and tools/deconz_read.py. Keywords: zigbee firmware, radio flash, zigbee_probe, ybl, coordinator, router, deconz, Z2M, ZHA.
---

# Zigbee radio (Midi)

The facts (roles, protocol, images) are `docs/zigbee.md`. Everything on the station is by the
`station-test` skill; the read and flash rules are `docs/stations.md`, the "Zigbee radio" item.

## 1. Building the images

`radio/build.sh` (system requirements are in the comment at the top of the script) →
`radio/out/zigbee-coordinator.ybl`, `radio/out/zigbee-router.ybl`.

## 2. The tool on the station

`zigbee_probe` (`satellite/crates/pulsar-probes/src/bin/zigbee_probe.rs`):
`bazel build -c opt --platforms=//platform/bazel/zig:<arch>_linux
//projects/station/pulsar/satellite/crates/pulsar-probes:zigbee_probe` →
`bazel-bin/projects/station/pulsar/satellite/crates/pulsar-probes/zigbee_probe`
(`AGENTS.md`, "Build and checks"). Modes:

- `zigbee_probe info` — the running firmware's version;
- `zigbee_probe [port]` — the coordinator firmware's deCONZ server (the default port is in the file
  header);
- `zigbee_probe flash <image.ybl>` — write an image; the output has a `writing … (version 0x…)` line.

The radio is held by either the daemon, the test instance or `zigbee_probe`: before it, `stop` and,
if started, `test-stop`. Send the tool and image with `push` (they land in `/tmp/pulsar-test/`), run
with `ssh "$host" /tmp/pulsar-test/zigbee_probe …`, where `host` is the same Midi SSH target from the
variable or file that `station.sh` uses.

## 3. Reading

The read rules are `docs/stations.md`, the "Zigbee radio" item: `tools/deconz_read.py` with the port
of `zigbee_probe` or the test instance.

## 4. Flashing (irreversible)

1. Only after an explicit user confirmation in this session; lock and `stop` by `station-test`.
2. Which image may be flashed — `docs/stations.md`, the "Zigbee radio" item; the images —
   `docs/zigbee.md`, ".ybl images and the bootloader".
3. `push` the image → `zigbee_probe flash /tmp/pulsar-test/<image>` → `zigbee_probe info`.
4. Check: the version in `info` matches the `version 0x…` from the `writing …` line of the `flash`
   command. A mismatch means stop and report.
5. On `start` the daemon compares the version in the radio with the role image
   `/data/pulsar/zigbee-<role>.ybl` and on a mismatch flashes the radio back (`decide` in
   `satellite/crates/pulsar-zigbee/src/service.rs`, with the exceptions there: no image, a previously
   rejected version). An image of another version lives only until such a `start`.
6. Do not touch the reset and boot lines by GPIO number (`docs/zigbee.md`, "Midi radio").
7. Finishing — the order in `docs/stations.md`, the "Lock" item.
