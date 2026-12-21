# Stage 0: measuring audio delay and UDP reachability

A procedure for the owner / primary before building `pulsar-call`. It changes nothing in the
firmware: only Pulsar's existing probe tools, temporary files in `/tmp/pulsar-test` and `nc`. Live
steps are with the owner's consent; the speaker must be on the LAN, the volume moderate.

The goal is three numbers:

1. **output delay** (dmix → speaker) from `pulsar-playback::Stats` through `sendspin_probe`;
2. **capture latency / FIFO** from `frontend_probe`;
3. **UDP reachability** from the VPN client (Mac; the phone the same way).

Without these numbers the choice between a "call" and a "walkie-talkie" cannot be made.

## 0. Preconditions

- The Mac is on the home LAN or in the VPN `lan` group; the speaker is `192.0.2.13`.
- ADB: `adb -s 192.0.2.13:5555 shell true` answers.
- No active call or alarm; music and Sendspin stopped.
- `maind` / the Yandex stack is already stopped (Pulsar in `pulsar` mode:
  `adb shell '/data/pulsar/ctl.sh status'` → `mode: pulsar`).

All temporary files are only in `/tmp/pulsar-test`; audio is neither committed nor published.

## 1. Build the probe tools

The active Midi is armhf. From the repository root:

```bash
bazelisk build -c opt \
  --platforms=//platform/bazel/zig:armhf_linux \
  //projects/station/pulsar/satellite/crates/pulsar-probes:player_probe \
  //projects/station/pulsar/satellite/crates/pulsar-probes:frontend_probe \
  //projects/station/pulsar/satellite/crates/pulsar-probes:sendspin_probe

mkdir -p /tmp/pulsar-test
adb -s 192.0.2.13:5555 shell 'mkdir -p /data/pulsar/probe /tmp/pulsar-test'
for b in player_probe frontend_probe sendspin_probe; do
  adb -s 192.0.2.13:5555 push \
    "bazel-bin/projects/station/pulsar/satellite/crates/pulsar-probes/$b" \
    "/data/pulsar/probe/$b"
  adb -s 192.0.2.13:5555 shell "chmod 755 /data/pulsar/probe/$b"
done
```

## 2. Stop the daemon (the probe owns the device)

`ctl.sh disable` would start the Yandex stack, which is not wanted. Stop only the supervisor and
daemon; the `enabled` mode stays:

```bash
adb -s 192.0.2.13:5555 shell \
  'killall supervise.sh 2>/dev/null; killall pulsar 2>/dev/null; sleep 2; pidof pulsar || echo "pulsar stopped"'
```

After the measurements, bring it back:

```bash
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh restart'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh status'
```

## 3. Output delay (dmix): `sendspin_probe` + `Stats`

`sendspin_probe` opens the same model output as a call (`pulsar-playback` → dmix `speakers`/`mini`)
and every 10 s prints a `pulsar-playback::stats` line:

```
48000 Hz/2 ch: ... output delay 42.3 ms (min 38.1, max 51.0), xruns 0, duck gain 1.00
```

This is the device's `snd_pcm_delay`: the dmix buffer plus hardware. This is the value that bounds a
call's downlink.

On the Mac (from `projects/station/pulsar`, dependencies in `tools/requirements.txt`):

```bash
python3 -m venv /tmp/pulsar-test/venv
/tmp/pulsar-test/venv/bin/pip install -r tools/requirements.txt
```

Terminal A, the probe (listens on `18928`):

```bash
adb -s 192.0.2.13:5555 shell \
  '/data/pulsar/probe/sendspin_probe 18928 pulsar-test 40 /tmp/pulsar-test/sendspin'
```

Terminal B, a server that sends a sine / FLAC (no louder than 15%):

```bash
/tmp/pulsar-test/venv/bin/python tools/sendspin_server.py 192.0.2.13 \
  --port 18928 --seconds 20 --volume 15
```

Write down 3-4 `output delay` and `xruns` lines. `xruns > 0` is a separate risk.

Repeat 3 times (cold / warm buffer). The value is the median of `last`, and `max` shows the buffer
jitter.

## 4. Capture latency: `frontend_probe`

`frontend_probe` captures `hw:0,2` (the Midi's 8 channels) and once a second prints:

```
t=  5s chunks  31 audio  31 music   0 (...) captured 1536 frames fifo 12 frames (8.0 ms) dropped 0
```

- `fifo N frames (X ms)` is how much capture is waiting to be processed; this is the lower bound of
  the capture → VQE delay.
- `chunks` / `audio` are 512 samples (32 ms) per VQE chunk.
- `dropped` is losses when processing falls behind; it must be `0`.

A 30 s run (with no playback):

```bash
adb -s 192.0.2.13:5555 shell \
  '/data/pulsar/probe/frontend_probe 30 --stream'
```

Write down the peak FIFO and the dropped count. `--record` for a raw WAV (all channels, S16) is
optional, for an offline analysis:

```bash
adb -s 192.0.2.13:5555 shell \
  '/data/pulsar/probe/frontend_probe 10 --record /tmp/pulsar-test/capture.wav 8'
adb -s 192.0.2.13:5555 pull /tmp/pulsar-test/capture.wav /tmp/pulsar-test/
```

## 5. Acoustic check (optional, but useful for AEC)

One process owns capture, another may play. `frontend_probe --record` writes all 8 channels: 0-3 are
microphones, 4-7 the speaker's hardware reference. Play a click through `player_probe` and one WAV
holds both the reference (channels 4-7) and the acoustics (channels 0-3). The onset difference =
acoustics + capture, and the reference's position relative to the recording start is a rough output
check.

Generate the click (48 kHz, 16-bit, mono) on the Mac:

```bash
python3 - <<'PY'
import math, struct, wave
rate, n = 48000, 2400
with wave.open('/tmp/pulsar-test/click.wav', 'wb') as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
    w.writeframes(b''.join(struct.pack('<h', int(12000*math.sin(2*math.pi*1000*i/rate)*(1-i/n))) for i in range(n)))
PY
adb -s 192.0.2.13:5555 push /tmp/pulsar-test/click.wav /tmp/pulsar-test/click.wav
```

`player_probe` needs a music url, an announce url and an HTTP base. The local click is enough for
both, and any HTTP server for `announce.flac`; the HTTP/HTTPS phases after the main scenario can be
ignored.

```bash
# Mac: serve click.wav as announce.flac on 8000
cd /tmp/pulsar-test && cp click.wav announce.flac && python3 -m http.server 8000
# Speaker, terminal A: a 15 s recording
adb shell '/data/pulsar/probe/frontend_probe 15 --record /tmp/pulsar-test/ref.wav 15'
# Speaker, terminal B (after 1-2 s): a click into Music
adb shell '/data/pulsar/probe/player_probe /tmp/pulsar-test/click.wav /tmp/pulsar-test/click.wav http://192.0.2.26:8000'
```

Replace `192.0.2.26` with the Mac's LAN address; `player_probe` caps its own volume at 0.2 and
restores it. Analyze the WAV in any editor; finding the first peak on channels 4-7 and 0-3 is enough.

## 6. UDP reachability of the speaker from the VPN

Check that the VPN client can send UDP **to the speaker** and get an answer. WebRTC uses ephemeral
ports; for the test take 50000/50001.

### 6.1 Mac on the VPN (`lan`), the speaker listens

On the speaker:

```bash
adb -s 192.0.2.13:5555 shell \
  'nc -u -l -p 50000 > /tmp/pulsar-test/udp-in.txt & echo listener-started'
```

On the Mac:

```bash
printf 'intercom-udp-hello' | nc -u -w 2 192.0.2.13 50000
adb -s 192.0.2.13:5555 shell 'cat /tmp/pulsar-test/udp-in.txt'
```

Expect `intercom-udp-hello`. If empty, UDP does not reach the speaker (check `occtl show users`, the
NAT table on CT 102, the station's INPUT chain).

### 6.2 The reverse direction (speaker → VPN client)

On the Mac find the VPN address:

```bash
ifconfig | awk '/^utun/{iface=$1} /inet /{if ($2 ~ /^10\.77\./) print iface, $2}'
```

On the Mac, a listener:

```bash
nc -u -l 50001
```

On the speaker, send to the Mac's address (substitute `10.77.0.x`):

```bash
adb -s 192.0.2.13:5555 shell \
  "printf 'intercom-udp-pong' | nc -u -w 2 10.77.0.x 50001"
```

Expect `intercom-udp-pong` in the Mac terminal. Checking both directions matters: WebRTC ICE checks
pairs both ways.

### 6.3 The phone

On the phone on the VPN, the same test from Termux (`pkg install netcat-openbsd`):

```bash
printf 'phone-udp' | nc -u -w 2 192.0.2.13 50000
nc -u -l 50001   # then send from the speaker to the phone's VPN address
```

Without Termux the Mac test is enough: the path VPN client → CT 102 → LAN is the same for the phone
(the `lan` group). Separately check that the phone gets a `10.77.0.x` address and sees `192.0.2.13`
(`ping`).

### 6.4 If UDP is closed

A temporary rule for the check only (remove it afterwards):

```bash
adb -s 192.0.2.13:5555 shell \
  'iptables -I INPUT -p udp --dport 50000:50010 -j ACCEPT; iptables -L INPUT -n | head'
```

Do not leave this rule in the firmware: `pulsar-call` must open exactly its own UDP port (or use
ICE/STUN), not a range.

## 7. Criteria and the decision

| Measurement | "Call" | "Walkie-talkie / PTT" | Stop |
|---|---|---|---|
| output delay (`Stats`, median) | < 80 ms | 80-150 ms | > 150 ms |
| capture FIFO (`frontend_probe`, max) | < 64 ms, dropped 0 | 64-120 ms | > 120 ms or dropped > 0 |
| UDP Mac ↔ speaker | both directions | — | any direction fails |

Also: `xruns == 0`, no `output delay` over 200 ms at the peaks. If UDP does not pass, coturn **will
not reduce the delay** — it is only for reachability; first fix NAT / the allow-list, then decide on
TURN.

Record the results (numbers, no secrets and no audio) in the PR / `docs/STATE.md` at rollout; this
procedure commits nothing itself.

## 8. Clean up

```bash
adb -s 192.0.2.13:5555 shell 'rm -rf /tmp/pulsar-test /data/pulsar/probe'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh restart'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh status'
```

Check that HA sees the speaker and the voice pipeline answers (a short `conversation.process`, by the
`station-test` skill, only with consent).

## 9. Results (measured live)

Stage 0 was done on the maintainer's station (Midi, armhf, a fork release):

| Measurement | Value | Conclusion |
|---|---|---|
| output delay dmix (`sendspin_probe`, Sendspin sink) | **124-160 ms** | above 80 ms: a clean "call" with a budget under 80 ms is unreachable on this dmix |
| xruns over a run | **0** | the device is stable, no extra buffer tuning needed |
| cleaned VQE stream chunk | **32 ms** (512 samples at 16 kHz) | repacketizing into 20 ms Opus is on the `pulsar-call` side |
| UDP from the VPN (10.77.0.0/24, masquerade) to the speaker | **passes** | TURN not needed |

Implications for the build:

- No TURN/STUN: the phone initiates ICE, the speaker answers as the `controlled` agent, the phone's
  candidate arrives peer-reflexive.
- The downlink delay limit is dmix, not the network. So `pulsar-call` outputs the far side's voice on
  a separate `Call` channel (`pulsar-playback`, 5 ms period, 30 ms buffer) and does not use the
  ANNOUNCE policy with its 200 ms prime. The resulting "network + buffer" delay on the station is on
  the order of 124-160 ms dmix plus a 40-100 ms jitter buffer; the `CallTuning` / `JitterBuffer`
  parameters stay configurable, and a live acceptance is a separate step with the owner's consent.
- Uplink: a 32 ms VQE chunk + 16→48 kHz resampling + 20 ms Opus ≈ 52-72 ms before sending, with 1-5 ms
  of network inside the LAN/VPN.
