# Station BLE gateway

A local Wi-Fi setup channel for the Yandex Station Midi, without the Yandex app
or cloud. It runs over Bluetooth Low Energy and does not switch Wi-Fi off.

## What it does

- The speaker advertises as `Station-Gateway`.
- A phone connects and writes SSID/PSK/token to GATT characteristics.
- The speaker adds the new network through the `wpa_supplicant` control
  interface (`/var/run/wpa_supplicant/wlan0`), keeps the old one and rolls back
  if the new one does not come up within 20 s.
- It turns BLE on by itself if Wi-Fi is down for more than 20 seconds.
- Three short mute-button presses open or close a manual 15-minute window.

## UUIDs

Service:

```text
a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d
```

| Characteristic | UUID | Access |
|---|---|---|
| SSID | `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c01` | read/write |
| PSK | `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c02` | write |
| Token | `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c03` | write |
| Commit | `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c04` | write |
| Status | `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c05` | read/notify |

## Client: nRF Connect (Android)

1. Open nRF Connect → Scan.
2. Find `Station-Gateway` → Connect.
3. Open service `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d`.
4. Write the Wi-Fi name (UTF-8) to `SSID`.
5. Write the password (UTF-8) to `PSK`.
6. Write the token from `/data/quasar/ble-gateway/token` to `Token` (6 digits;
   file `0600`, do not publish).
7. Write `1` to `Commit`.
8. Read `Status`:
   - `CONNECTING`: trying;
   - `CONNECTED`: connected;
   - `ERROR:...`: failed, retry is possible.

Token:

```bash
adb -s 192.0.2.13:5555 shell cat /data/quasar/ble-gateway/token
```

If nRF Connect does not do a long write of the password, enable `Write` with
response / long write in the characteristic settings. The server supports an
offset (BlueZ sends a `uint16`).

## Button

- **1 press**: the stock hardware mute; `SW_MUTE_DEVICE` is read by Pulsar, the
  gateway only logs the press.
- **3 short presses**: open or close the gateway window for 15 minutes.
- **4 presses**: toggle the Bluetooth A2DP receiver; the adapter becomes
  discoverable/pairable for **90 seconds** and a phone plays to the speaker
  through `bluealsad`/`bluealsa-aplay`. After the window discoverable/pairable
  turn off, `btMode` resets (the next 4 presses enable it again), an
  already-paired phone keeps its A2DP link, and Wi-Fi is asked to
  `wpa_supplicant reconnect`.
- **5-second hold**: open the gateway window for 15 minutes (a replacement for
  the stock Yandex setup, which is unavailable without `maind`). There is no
  audio or LED confirmation: watch `Station-Gateway` in nRF Connect or
  `/data/quasar/ble-gateway/status`. BlueZ may show the alias "My Favourite
  Yandex Station No. 18921" (a stock BlueZ alias); go by the service UUID
  `a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d`.
- **Hold during power-on**: factory reset, do not do it.

Short presses are grouped over 1.5 seconds, so the 3rd press of four does not
open the gateway early. Events are read from `/dev/input/event2` passively,
without `EVIOCGRAB`: Pulsar and the gateway can read them at once. The gateway
reacts only to `EV_KEY`/`KEY_MUTE` (values 1/0); other input-device events are
ignored.

**Important:** on this combo chip discoverable Bluetooth can drop Wi-Fi/HA, so
the 4-press window is capped at 90 s, after which the gateway asks Wi-Fi to
reconnect. If Wi-Fi is gone anyway, `Station-Gateway` remains an emergency
channel.

## Auto mode

- If `wlan0` is not `COMPLETED` for more than 20 seconds, BLE turns on by
  itself.
- After a successful connection and with no manual window, it turns off.
- After an error it stays on for a retry.
- While a Wi-Fi apply is in flight, an auto tick does not start a second apply.

## Running on the speaker

```bash
# once
adb -s 192.0.2.13:5555 push bazel-bin/projects/station/ble-gateway/crates/ble-gateway/ble-gateway /data/quasar/ble-gateway/ble-gateway
adb -s 192.0.2.13:5555 push station/start.sh /data/quasar/ble-gateway/start.sh
adb -s 192.0.2.13:5555 push station/stop.sh /data/quasar/ble-gateway/stop.sh
adb -s 192.0.2.13:5555 push station/status.sh /data/quasar/ble-gateway/status.sh
adb -s 192.0.2.13:5555 shell 'chmod 755 /data/quasar/ble-gateway/*.sh /data/quasar/ble-gateway/ble-gateway; /data/quasar/ble-gateway/start.sh'

# check
adb -s 192.0.2.13:5555 shell /data/quasar/ble-gateway/status.sh
```

`station/start.sh` runs `ble-gateway --auto=true --log …`.

## CLI

```
ble-gateway [OPTIONS]

  --auto[=<BOOL>]              auto mode (default true; --auto, --auto=false, --auto=1)
  --log <PATH>                 append log instead of stderr (directory is created)
  --log-level <FILTER>         default level (RUST_LOG wins), default info
  --token-file <PATH>          default /data/quasar/ble-gateway/token
  --button <PATH>              default /dev/input/event2
  --dry-run                    do not touch Wi-Fi, Commit replies DRY_RUN_OK
  --no-button                  do not open on the button
  --force                      turn BLE on at start
  --test-wpa                   add/fill/remove a temporary network and exit
  --control-addr <ADDR>        default 0.0.0.0:8099; an empty string disables HTTP
  --control-token-file <PATH>  default /data/quasar/ble-gateway/control-token
  --wpa-ctrl <PATH>            default /var/run/wpa_supplicant/wlan0
  -h, --help                   help
  -V, --version                version
```

`--test-wpa` returns 0 if the temporary network is added, filled and removed,
otherwise a non-zero code.

## Architecture

- `gateway`: shared state; status is a `tokio::sync::watch` (the `status` file,
  GATT notify, HTTP). Commits go through an `mpsc` to one worker, and apply is
  serialized further, so two parallel Commits do not produce two
  `SELECT_NETWORK`.
- `wifi`: the `wpa_supplicant` control-interface client and apply/rollback; the
  `SET_NETWORK` value (possibly a password) never reaches errors.
- `gatt`/`bluetooth`: BlueZ over `zbus`, pure Rust, no libdbus (`bluer` needs
  libdbus and is not used). `bluealsad`, `bluealsa-aplay`, `bt-agent` are
  external processes.
- `button`: parses `input_event` and runs the gesture state machine; `control`
  is axum + `home-http` bearer, with the routes that
  `projects/home-assistant/ha-voice` reads.
- `bin/bletest`: a D-Bus client for checks on the speaker.

## HTTP control (for HA)

The gateway serves LAN-only HTTP on `0.0.0.0:8099`; auth is a bearer token from
`/data/quasar/ble-gateway/control-token` (0600, created on first start):

```bash
TOKEN=$(cat /data/quasar/ble-gateway/control-token)
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8099/status
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8099/gateway/on
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8099/gateway/off
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8099/bluetooth/on
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8099/bluetooth/off
```

HA uses `rest_command` + `intent_script`; the files are in
`../../home-assistant/ha-voice/`. Do not publish the token; do not expose port
8099 to the internet.

## Dry-run

To check GATT without changing Wi-Fi:

```bash
/data/quasar/ble-gateway/ble-gateway --dry-run --auto=false --no-button --force \
  --log /data/quasar/ble-gateway/test.log
```

The process keeps running. The start is successful when the log reaches
`status=READY`; then stop it with `kill <pid>`. `DRY_RUN_OK` is not printed at
start: it is the status a client gets after writing `Commit` over Bluetooth.

If the installed gateway is still running, a `bind control HTTP` warning is
expected: it holds port 8099.

## Rebuild

```bash
bazel build -c opt --platforms=//platform/bazel/zig:armhf_linux \
  //projects/station/ble-gateway:ble-gateway
# binary: bazel-bin/projects/station/ble-gateway/crates/ble-gateway/ble-gateway

bazel test //packages/rust/... //projects/station/ble-gateway/...
```

`bazel test` runs the unit tests, `clippy` (warnings = errors) and `rustfmt`;
the toolchain is hermetic zig + `rules_rust` from the root `MODULE.bazel`.

Replacing it on the speaker and recording `deployed_sha256`:
[`docs/STATION-SOFTWARE.md`](../../../docs/STATION-SOFTWARE.md), "BLE gateway
update".

## `bletest`

```bash
./bletest --destination :1.4 3 1          # write Commit
./bletest --destination :1.4 --status 4   # read Status
```

## Rollback

```bash
/data/quasar/ble-gateway/stop.sh
# remove the hooks from /data/quasar/onboot.sh and /data/quasar/rootkeeper.sh
rm -rf /data/quasar/ble-gateway
```

Wi-Fi profiles are not removed. The rootfs/OTA are not changed.
