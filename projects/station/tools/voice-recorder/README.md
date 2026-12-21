# Local voice collection for the wake word model

A temporary tool: a web UI on the Mac, the speaker microphones, WAV and JSON
only in a private folder on the Mac. It does not train or replace the model.

## Modes and limits

Normal operation is unchanged until you press "Enable recording mode" and
confirm consent. For the session Pulsar is stopped with a clean SIGTERM and its
existing supervisor processes are paused with SIGSTOP. A standalone
`voicestream` reads the same `pulsar-audio` / VQE_OMNI_WITH_GAIN output: 16 kHz
mono PCM S16LE. Wake and local-command detection is off; there is no HA
controller in the process. The first ~1 s of VQE is skipped.

**During the session the voice assistant, music and other Pulsar features are
unavailable.** Do not engage the hardware mute; it can switch off the
microphones themselves. When the session ends the supervisor gets SIGCONT and
starts the previous Pulsar. This is not a binary swap: `pulsar`, `state.conf`,
Noise/Sendspin keys, `enabled`, init scripts, HA, network and SSH auth are
untouched. Stock Pulsar may keep its own settings on a clean exit. External
events and playback paused mid-way are not guaranteed to resume: start recording
with music stopped and no alarm pending.

The stream goes over SSH as binary **without a PTY**, with a known-host-key
check. Firmware ADB offers only a PTY and cannot carry the binary stream; it is
used only to copy the temporary helper into `/tmp`. No new ports, keys, services
or autostart are created on the speaker.

## Setup

You need Rust/cargo-zigbuild, an ARM target and Zig 0.14.1. The helper is a
member of the root Cargo workspace and uses Pulsar's audio/core crates.

```sh
.venv/bin/pip install -r projects/station/tools/voice-recorder/requirements.txt
# only if Zig is not installed yet:
.venv/bin/pip install ziglang==0.14.1
projects/station/tools/voice-recorder/build-helper.sh
```

Another Zig: `ZIG=/path/to/zig .../build-helper.sh`. The binary and target cache
stay in `local-data/local-tools/voice-recorder-target/`. Helper dependency
versions are in the root `/Cargo.lock`. The build is armhf; check the ABI of
other models before running.

Create a private `local-data/voice-recorder/connection.json` (chmod 600):

```json
{
  "station": "192.0.2.13:5555",
  "ssh_target": "root@192.0.2.13",
  "ssh_key": "~/.ssh/station_ed25519",
  "port": 8765
}
```

Use real local addresses outside Git; the key is `~/.ssh/home-lab/station_ed25519`
(`mise run secrets:pull`). Password fallback: `credentials` is the path to a
temporary file with a table row `| SSH password | \`<password>\` |` (the password
is OpenBao `secret/infra/station/access#ssh_root_password`); delete the file
afterwards. The password is never copied into config, subprocess arguments, the
browser or code. An unknown or changed SSH host key is rejected; do not disable
that check. The tool installs no keys or access settings.

## Use

1. Double-click `start.command` or run it from Terminal.
2. Open `http://127.0.0.1:8765`. Starting the server switches nothing on the
   speaker. Do not run several instances.
3. Stop music, make sure no alarm or assistant is needed now. Confirm consent
   and enable recording mode. Wait for a live audio level.
4. Pick "Training", a block and a note on distance and surroundings. Start a
   take, wait a second and speak 10-15 examples with 2-3 s gaps. Press "Save
   take". You do not need to say the block name.
5. Continue with other blocks. A voice take is at most 8 minutes, a background
   take at most 8 minutes (and no longer than the session's remainder); one
   session is at most ~9.5 minutes. Create a new session to continue.
6. Press "End session and restore the assistant", wait for confirmation that
   Pulsar started. Now you can play the WAV back. Failed takes are excluded
   reversibly; the originals stay. Listen on headphones; do not play examples
   through the speaker, which would trigger the assistant again.
7. Record the evaluation set in a separate session later and pick "Evaluation".
   Do not use the same take for training and evaluation.

A good first pass: 30 normal, 30 relaxed, 20 quiet, 20 whispered and 40 with
commands, across several sessions. Start with one short take and an audio check.
Background without a wake word and specific false triggers are collected
separately. The speaker does not play music by itself in this mode; use an
external source for TV/music examples. Collecting audio during the speaker's own
Sendspin playback would need a different mode.

Each take: a WAV plus JSON (block, train/test, session, note, frame count, peak,
duration, SHA256, interruption and exclusion). Default:
`local-data/voice-recorder/recordings/`. No automatic normalization, denoising,
silence trimming or cloud upload. Recording post-VQE suits the detector but
cannot recover the raw microphone channels or diagnose VQE-lost whisper.

## Drop protection and recovery

- The page confirms activity; without it the local server stops the session
  after ~10 s. Closing the page also sends stop.
- A standalone watchdog on the speaker checks the heartbeat every 2 s. On
  ~12 s heartbeat loss it kills only our helper and resumes only the previous
  supervisor PIDs, checking the cmdline.
- Regardless of the connection the helper has a 600 s limit. The watchdog has
  its own 600 s limit. A shell EXIT/HUP/INT/TERM trap restores the supervisor.
  None of this survives a power, kernel or storage failure.
- Stop saves the finished take; on a drop the current take is marked
  interrupted. If the server itself is force-killed a WAV may stay with an
  unfinished header: such files have no JSON and are not listed.

If the UI does not confirm recovery, check the connection first. Explicit
recovery of **this integration only**:

```sh
projects/station/tools/voice-recorder/start.command --recover-device
```

It stops our helper and resumes the saved supervisor PIDs. If those are already
gone, diagnose and restore stock Pulsar per `docs/OPERATIONS.md`; do not bring
up another stack automatically.

## Full removal

1. End the session and confirm Pulsar is running.
2. Run `start.command --remove-device`: it removes only `/tmp/voice-recorder/`,
   and refuses while a lock is active. Speaker keys, config and services are
   untouched.
3. Stop the local server with Ctrl+C. There is no autostart on the Mac.
4. Remove the recordings and cache (`local-data/voice-recorder/`,
   `local-data/local-tools/voice-recorder-target/`) separately, only when they
   are no longer needed.

On a speaker reboot `/tmp` is cleared and stock Pulsar starts as usual. No
recording-mode startup flag is created.

## Checks

```sh
.venv/bin/python -m unittest discover -s projects/station/tools/voice-recorder -p 'test_*.py' -v
node --check projects/station/tools/voice-recorder/web/app.js
sh -n projects/station/tools/voice-recorder/session.sh
sh -n projects/station/tools/voice-recorder/recover.sh
```

Do not run a live recording as a hermetic test. Voice recordings, the connection
config and diagnostics must not reach Git or a public report.
