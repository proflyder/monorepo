# Bluetooth speaker mode

User-facing behaviour is in [README, "Bluetooth speaker mode"](../README.md#bluetooth-speaker-mode).
The mode is experimental: the availability of the software interfaces does not mean the audio and
independent controls are verified on this model and firmware version. In the Ricardo profile the
mode is accepted only on the Midi.

Control from HA uses the same channel as the other entities. Without a key the API is reachable by
LAN hosts; outside an isolated setup use a [Noise PSK](../README.md#api-encryption).

## Audio-output ownership

- BlueZ and BlueALSA stay firmware services. Incoming A2DP needs Adapter1 for `hci0`, BlueALSA's
  `A2DP-sink` profile and its ALSA plugin. To check before a phone connects, use the `Adapters` and
  `Profiles` of the
  [`org.bluealsa.Manager1` interface in BlueALSA 4.1.0](https://github.com/arkq/bluez-alsa/blob/v4.1.0/doc/bluealsa-api.txt#L1-L19).
  pulsar stops only the stock `/usr/bin/bluealsa-aplay`, managed by `/etc/init.d/S53bluealsa-aplay`.
  Without a verifiable way to restore it after a stop and rollback, the audio output is not taken:
  restoring it needs `dbus-send` and `flock`.
- `PULSAR_BT_MANAGED=1` and the passed `PULSAR_BT_OWNER` are the supervisor-daemon contract. The
  daemon receives them only if `pulsar --version --supervisor-protocol` prints `pulsar-bt-managed/1`
  and `ctl.sh bt-restore --owner-lock` prints `pulsar-bt-owner-lock/2`; otherwise the daemon starts
  without a takeover and Bluetooth stays stock. The snapshot
  `/data/pulsar/.pulsar-bt-owner.<boot_id>` holds the original `Pairable`, `Discoverable` and the
  presence of the stock player (`v2` and three `0`/`1`). A snapshot from another boot is not applied,
  and the old `/tmp/pulsar-bt-owner` snapshot is restored before the first new takeover.
- The supervisor binds the snapshot to the current boot's binary (the hard link
  `.pulsar-bt-executable.<boot_id>/pulsar`; the installed binary path is passed in
  `PULSAR_INSTALLED_BINARY` so an update changes it, not the link). Restarting the same binary keeps
  the confirmed snapshot, and the pairing window closes on stop (`ctl.sh bt-restore --hide`). A
  `<snapshot>.pending` file means an unfinished takeover or restore: a snapshot in that case does not
  permit taking the output again. Before starting another binary (including `.prev` after five
  crashes), `ctl.sh disable`, `rollback` or continuing an interrupted operation, the supervisor
  restores the stock path through `ctl.sh bt-restore`. On an error the snapshot stays, the supervisor
  retries with a backoff and starts neither another binary nor the Yandex stack.
- The daemon and `ctl.sh` serialize the takeover and restore through `.pulsar-bt-lock` next to the
  snapshot. A test instance uses a separate snapshot and `test-start --bt` with a separately loaded
  `ctl.sh`, see the [station protocol](stations.md). The ownership, rollback and restore scenarios
  are checked by `satellite/deploy/test-bt-ownership.sh` (Bazel
  `//projects/station/pulsar/satellite:bt_ownership_test`).
- `state.conf` holds only `bluetooth_enabled=0|1`. Pairs stay with BlueZ, and the window does not
  carry across a restart. `Pairable` and `Discoverable` are adapter flags, not proof of audio
  admission. A forbidden source has only the remote A2DP Audio Source profile closed, not the whole
  device connection.
- A new phone needs a pairing agent on the system bus. When the pairing window opens pulsar starts
  `/usr/bin/bt-agent -c NoInputNoOutput -d` unless one is already running; nothing else on the
  speaker does. The agent stays, and outside the window the adapter is not pairable.
- Input binds to the `A2DP-sink` / `source` PCM1 and its Device1, output uses the model's usual
  playback PCM. `SoftVolume=true` means BlueALSA already applied the volume to the samples. In native
  mode the level of the chosen `MediaTransport1` is used if available, otherwise `PCM1.Volume`;
  per-channel mute bits come from PCM1. These values are not written to the ALSA Master.
- If the first probe before a takeover fails, the Bluetooth entities are absent until the next Pulsar
  start. The reason is in the log (`bluetooth: unavailable until Pulsar restarts`). A confirmed
  snapshot lets Bluetooth be restored when the firmware services return, without a Pulsar restart.

## Source priority

Every audio start gets a sequence number (`pulsar_core::audio_start_order`): the phone's first
frames or AVRCP `Playing`, local music entering PLAYING, the start of a Sendspin stream. The
controller gives the output to the latest start. A phone that started later stops local music,
releases the Sendspin receiver and sends the group a pause (on failure, leaves the group). A later
local start displaces the phone, which the service sends an AVRCP `Pause`. There is no automatic
resume.

Difference from upstream: upstream assigns the Sendspin start order in the sink-setup callback and
confirms it with written frames. The fork does not rewrite Sendspin for this; the order is assigned
on the stream-start event in the controller.

## Entity keys

| Entity | upstream | fork |
|---|---|---|
| Switch "Bluetooth speaker" | 41 | 44 |
| Text sensor "Bluetooth" | 42 | 45 |
| Action `bt` | 43 | 46 |

Keys 41-43 in the fork are taken by "Microphone gain", "Wake sound" and "Clock colon blink".

## Status line

The "Bluetooth" text sensor uses these values; the switch reports the permission separately:

| String | Meaning |
|---|---|
| `off` | incoming Bluetooth audio is off |
| `ready` | allowed, no source and the window closed |
| `discoverable` | the new-pairing window is open |
| `connected: <name>` | one phone accepted; a ` (playing)` or ` (paused)` suffix is possible |
| `error: <reason>` | no working path, or the adapter flags could not be set |

An AVRCP MediaPlayer1 is not required for playback. Without a player the `bt` action does not send
commands to a guessed path.
