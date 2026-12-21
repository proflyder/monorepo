# Station protocol

Rules for agents and people testing pulsar on live stations: what is allowed, in what order and
under what conditions. It does not describe the [`tools/station.sh`](../tools/station.sh) commands
(the helper implements these rules; what each command does is in its usage and comments) or hardware
facts (the wiki and model docs, index at [hardware.md, "Models"](hardware.md#models)): code
behaviour is in the code, reasons in the docs.

- **Addresses.** `tools/station.sh` takes the SSH target (an SSH alias or `user@host`) from
  `PULSAR_MIDI`, `PULSAR_LITE2`, `PULSAR_MINI`, or, if the variable is empty, from the single line
  of `${XDG_CONFIG_HOME:-$HOME/.config}/pulsar/stations/{midi,lite2,mini}` for the chosen model.
  Addresses do not reach the repository ([AGENTS.md](../AGENTS.md#git), "Git"). Without a target the
  check is blocked; the script does not scan the network or pick a device itself.
- **Lock.** Anything that changes station state runs only under your own lock. The `PULSAR_TAG`
  label must make clear whose work it is (branch, task).
  - Declare the duration honestly; a live swap is at least 30 minutes (the script does not check
    this).
  - Another's lock is cleared only with `break-lock`.
  - Session end order: `test-stop` (if used) → `start` or `restore` → `cleanup` → `unlock`.
- **Hardware tests** (audio, player, Sendspin sink, LED, clock, input, sensor, radio) and **any
  ESPHome API tests** (`api_selftest`, a test instance) run only with the service stopped (`stop`;
  [AGENTS.md](../AGENTS.md#station-safety), "Station safety"):
  - if `stop` refuses because the station is in Yandex mode, the status is `blocked: station in
    Yandex mode`, report it to the owner;
  - after the test, `start`.
- **Network tests without the API** (mDNS probe, arbitration, HTTPS) may run with the daemon up:
  - only on alternative ports (16054 and so on);
  - mDNS only with the service type `_pulsartest._tcp`, never `_esphomelib._tcp` or
    `_sendspin._tcp`;
  - do not connect to the live daemon's ports 6053, 6638, 8928 (the port list is in
    ["Ports and test mode"](architecture.md#ports-and-test-mode)).
- **A test daemon instance.** Only with the service stopped ("Hardware tests") and only on offset
  ports; ESPHome API clients connect to it (or to `api_selftest`), not to the live daemon. Stop it
  before `start` (`test-stop`). The command order is the skill `station-test`.
- **A process killed during audio.** A test that kills a playing process (`kill -SEGV`/`kill -9` of
  a test instance or probe during a call, TTS or music) leaves a stale dmix lock, and the station is
  silent until a reboot (["Stuck dmix lock"](hardware.md#stuck-dmix-lock)). After such a test,
  cleanup is mandatory (`cleanup`); by hand, only per ["Stuck dmix lock"](hardware.md#stuck-dmix-lock).
- **Live swap**: `swap <binary>` → watch the log → `restore` is mandatory.
  - A Midi in the `pulsar-coordinator` role: a live swap only under two conditions:
    1. A read-only read by `tools/deconz_read.py` of the test instance (16638) matches a read by
       `zigbee_probe` of the installed version with the service stopped: device state, MAC, PAN,
       ext PAN, channel and NWK update id. The `zigbee_probe` port is passed explicitly —
       `zigbee_probe 16639` (without an argument it listens on 6639).
    2. The owner confirmed a fresh Z2M/ZHA backup.
    - Without confirmation, no swap on the Midi; the item goes to the owner's checklist.
- **Volume.** The cap for sound tests and the owner's consent are in
  [AGENTS.md](../AGENTS.md#station-safety), "Station safety". Before sound scenarios check the
  volume: on Midi/Lite 2 with `amixer -c0 cget/cset name='Master Playback Volume'`, on the Mini
  there is no hardware scale ([mini.md, "Audio"](mini.md#audio)) — via the API (`volume`).
- **Zigbee radio.**
  - Read only with the raw script `tools/deconz_read.py`. A connection displaces the current deCONZ
    client (Z2M/ZHA disconnect), so the script runs only against a test instance (16638) or the
    `zigbee_probe` port with the service stopped, never against the live daemon's 6638. zigpy,
    `ControllerApplication`, write parameter and network-state changes are forbidden.
  - Flash only the current role's image from `state.conf`
    (["Roles and state.conf"](zigbee.md#roles-and-stateconf)): `zigbee-coordinator.ybl` for
    `pulsar-coordinator`, `zigbee-router.ybl` for `router`. In the `off` role, do not flash.
- **`/tmp` is tmpfs** (sizes by model in ["RAM and tmpfs"](hardware.md#ram-and-tmpfs)): at session
  end, `cleanup`.

## station.sh

The remote `tools/station.sh` commands run on the station in busybox ash. The Python clients
`tools/esphome_check.py` and `tools/sendspin_server.py` install dependencies from
`tools/requirements.txt`; `tools/deconz_read.py` uses only the standard library.
