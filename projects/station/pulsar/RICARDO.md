# Ricardo profile of the Rust Pulsar fork

This fork is the Ricardo Rust profile of Pulsar for the Station Midi
installation. The code lives in the monorepo at `projects/station/pulsar/`; releases are
CI-computed versions `v0.6.NNN` (manual `v0.5.10NN` before) published to GHCR (see "Releases and
deploy"), and the station runs the latest such release, the current one is recorded in the monorepo
`docs/STATE.md`.

Base: `Morvex885/pulsar` `v0.9.0` (history keeps the earlier merges since `v0.5.4`).
Deliberate deviations from upstream are listed below.

## Upstream merge and Cargo.toml

Pulsar is a member of the single root Cargo workspace: `projects/station/pulsar/satellite` has no
workspace `Cargo.toml`, `Cargo.lock`, `crate-universe.lock` or `rust-toolchain.toml` of its own. The
upstream patch (`git diff vA..vB` → `git apply -3`) is applied as usual, but its manifest edits are
carried over by hand:

- versions and features from the upstream `[workspace.dependencies]` are added or updated in the root
  `/Cargo.toml`; the crate manifests stay with `{ workspace = true }`;
- the shared `[workspace.package]` (edition 2024, license) and `[workspace.lints]` are in the root
  too; upstream `[profile.*]` edits map onto `release`/`station` in the root file, while the real
  artifact flags come from Bazel;
- after the port: `cargo metadata` (rebuild `/Cargo.lock`), `CARGO_BAZEL_REPIN=1 bazel build ...`
  (rebuild `/crate-universe.lock`) and an ordinary PR.

## What this profile keeps

- ESPHome Native API satellite and Sendspin / Music Assistant endpoint.
- Spotify Connect and phone → speaker transfer through the existing HA/MA
  routing.
- Native Yandex VQE, stock command spotter (`стоп`, `громче`, `тише`,
  `пауза`, `продолжи`, `дальше`, `назад`).
- The stock «Алиса» / «Яндекс» spotters as a rollback path; the HA API still
  advertises them, but the default is `ricardo`.
- Hardware mute, action button, ring, clock, volume curve, timer/alarm
  announcements and duck/resume.
- Bluetooth speaker mode on the Midi (upstream #96, deviations below).

## What is changed for this installation

| Area | Change |
|---|---|
| Wake word | New on-device «Рикардо» detector, same microWakeWord model as the deployed fork build; `wake_word=ricardo` is the default. The station runs the private v28 (`projects/station/configs/wakeword-personal.json`, model-only); versions, data and the from-scratch recipe — [docs/WAKE-WORD.md](../../../docs/WAKE-WORD.md). |
| Pre-roll | The wake event carries 256 ms (8 chunks) of VQE-cleaned audio taken from the shared 1.024 s ring (upstream `wake_preroll` rule `Fixed(8)` for the `ricardo` id), so «Рикардо, включи свет» does not lose its first syllables. The upstream `WakePreroll` switch and `wake_preroll=` key control it. |
| Silent cancel | `stt-no-text-recognized` is treated as a cancel, not as an error ring. |
| Repeated wake | A wake word heard during LISTENING / PROCESSING ends that dialog (`voice_request_stop`) and starts a new one with the wake earcon; during SPEAKING the answer is cut and the new dialog starts. A station that loses wake arbitration does not cut its answer. Late events of a replaced started run are dropped (its RUN_END is treated as stale). |
| `стоп` | The local command spotter is off during LISTENING/PROCESSING/arbitration. «Рикардо, стоп» reaches HA, which stops the alarm and restores the music. |
| `отмена` | Recognized after the wake word as the request, it is an HA custom intent (`StationCancel`) with no speech and no side effects: no TTS answer and no fallback to the conversation agent. The stock command model has no «отмена», so a mid-call «отмена» without a repeated wake word is not detected locally. |
| Local commands | The command spotter runs while something plays and for 10 minutes after this speaker's music or the Bluetooth phone is paused (`RESUME_LISTEN_MS`), and is off during a voice request or a call; upstream keeps it always on. Before that «продолжи» was not heard on pause, because the spotter was off. In the paused window only «продолжи» and «играй» are accepted, so speech in the room cannot skip tracks or change the volume; a new pause restarts it, and after it the wake word is needed. If Sendspin refuses «назад», the station fires `voice_previous` on the "Button" event and the HA automation `station_voice_previous` switches the track by the current music route. |
| Nearest station | Default `nearest_answers=false`: this installation has one station and the 250 ms arbitration window only adds latency. It can be turned back on in HA. When on, music ducks at the wake word together with the listening indication and is restored if the claim is lost or ends without a dialog. |
| Zigbee | Runtime initialization is disabled (`FEATURES.zigbee = false` in `satellite/crates/pulsar/src/controller/wiring.rs`); the radio and the `zigbee-*.ybl` assets are left untouched. |
| Wake sound / Clock colon blink | Upstream `v0.6.2` entities «Wake sound» (`wake_sound=`) and «Clock colon blink» (`clock_colon_blink=`), both on by default. Upstream numbers them 39/40, but those keys belong to the fork's «Follow-up duration» and «Громкость объявлений» (announce volume), so here they are 42/43; HA keeps its registry by key, so the fork's existing entities do not move. |
| Wake sound (v0.7.0) | Upstream #91: the start earcon also plays on a follow-up turn and after `start_conversation`, unless an announcement or a closing earcon is still playing. The upstream «no reply» cancel earcon on `stt-no-text-recognized` / listen timeout is not taken: such a turn stays silent (see «Silent cancel»). |
| Assist slot phrase | Upstream #95: `VoiceAssistantRequest.wake_word_phrase` is the selector label of the active model (`logic::wake_word_phrase`: «Алиса», «Яндекс», «Рикардо»), the same string HA shows, so HA picks the matching Assist slot instead of the first pipeline. The fork keeps its fixed wake-word list `alisa` / `yandex` / `ricardo` with Russian labels. |
| Not taken from v0.7.0 | Activation phrases from firmware models (#69, #90 and the wake-model part of #94/#95): the fork's list is fixed and its default is the custom `ricardo` detector, which the dynamic list does not know. ESPHome deferred config replies after FIN (#94) depend on that handshake. Lite 1 (#92) and Station 2 panel indication (#86): models outside this profile. Upstream's Mini 2 Bluetooth notes and its `KEY_PLAYPAUSE` button (#96) are not taken: Midi only. |
| Bluetooth speaker mode | Upstream #96 (continuing #89), ported by hand: new crate `pulsar-bt` (incoming A2DP over stock BlueZ/BlueALSA, one phone, 2-minute pairing window, AVRCP), the upstream `supervise.sh` / `ctl.sh` ownership protocol (`pulsar-bt-managed/1`, `pulsar-bt-owner-lock/2`, snapshot `.pulsar-bt-owner.<boot_id>`, `ctl.sh rollback` / `bt-restore`) and its shell test `satellite/deploy/test-bt-ownership.sh`, unchanged. Deviations: entity keys are 44 (switch «Bluetooth speaker»), 45 (text sensor «Bluetooth»), 46 (action `bt`) because upstream's 41–43 are the fork's «Microphone gain», «Wake sound» and «Clock colon blink». The voice trigger is the HA STT text «включи / выключи блютуз» in a dialog opened by the wake word (`ricardo` by default, fixed list), handled locally and silently cancelled (`logic::stt_bluetooth`), because the fork's command spotter is off during a dialog; upstream's command-model phrase, its post-wake window and the `pulsar-bt/1` arbitration claim for stations without Assist are not taken, so the voice path needs Assist. The Sendspin hand-off keeps the fork's Sendspin: the start order is taken when the controller sees the stream start (not in the sink callback), and Bluetooth taking over releases the sink, sends Pause to the group and leaves the group if Pause is refused. The fork's `bluetooth_enabled` key is appended to `state.conf`; older binaries ignore it. Bluetooth needs the installer's new scripts; an update from HA replaces only the binary and keeps Bluetooth stock until then. Device acceptance with a phone is pending. |
| Local endpointing | `local_endpointing=` in `state.conf`, default `1`, appended after `bluetooth_enabled=`; older binaries ignore it. The process variable `PULSAR_LOCAL_ENDPOINTING` (`1`/`0`) overrides the file for one run. The rule and its log line are in README.md. Before this key the setting lived only in the process environment and every update, rollback or reboot turned it off. |
| Announce volume | `announce_volume` number «Громкость объявлений» (0–100 %, step 5, default 0 %): a floor on the model curve for `assist_satellite.announce` and TTS answers only, not the timer ring, earcons or music. Speech plays at `max(curve_gain(announce), curve_gain(master))`, never above unity channel gain (`clamp_gain`), so it is never quieter than the master. On hardware-volume models (Midi) the PCM path cannot exceed the master, so speech plays at the master and the floor has no audible effect; on software-volume models it can lift speech up to full scale. While speech plays the ducked music is held at least 12 dB under it (`MAX_MUSIC_UNDER_SPEECH`; the 0.15 duck already gives 16.5 dB), using the existing ramps. No gain above unity, so no limiter. Persisted in `state.conf`; older files keep their saved value. |
| Call | New crate `pulsar-call` (WebRTC on `str0m`) and a separate `Call` output channel: a call to the speaker is an intercom, the station answers itself. Spotters and music are off for the call, mute silences only the uplink, the action button hangs up. Without provisioning (`/data/pulsar/intercom_*`) the module is off and the station's behaviour does not change. |
| HA media state | `MediaState::Announcing` is published to Home Assistant as `PLAYING`: HA 2026.10's ESPHome media player knows only NONE/IDLE/PLAYING/PAUSED/OFF/ON and raises `KeyError: MediaPlayerState.ANNOUNCING` in its state subscription, losing the update. Pulsar's internal ANNOUNCING (ducking, announcement callbacks, `media_player` entity state) is unchanged; only the wire value differs. |
| Assist response gain (not taken) | Upstream #106 and #119 (number «Assist response gain», a dB boost for TTS answers with a look-ahead peak limiter) were ported in v0.9.0 and removed again. The fork already sets speech with «Громкость объявлений» on the volume curve, as a floor capped at unity channel gain; a second dB control multiplied on top of that duplicated the control. Key 48 stays retired and is not reused. Older `state.conf` files with `speech_gain_db=` load fine: the key is ignored and dropped on the next save; the previous binary reads a file without it as 0 dB. The announce writer is the pre-v0.9.0 one (gain ≤ 1 scaling) plus the `Ok(0)` stop when the device accepts no frames. |
| Thinking sound (v0.8.0/v0.9.0) | Upstream #108 with the louder cues of #118: select «Thinking sound» (Off, Triplet, Knock, Bamboo, Radar, Pixel, Rise; default Off), key 49 (upstream 46 is the fork's `ACTION_BT`), `thinking_sound=` appended to `state.conf`. The first cue plays 3 s after HA's `intent-start`, then every 3 s until the answer, an error, run end or the end of the dialog; it never replaces anything already queued on the announce channel (`play_idle_announce`) and the answer replaces it. Changing the selection outside a dialog plays it once as a preview with music ducked. The fork also skips the cue during a call. The six WAVs (`satellite/crates/pulsar/assets/thinking-*.wav`, synthesized upstream, no voice) are embedded in the binary and served through a `memfd`; they are the only tracked `.wav` files (`PUBLIC_MEDIA_ASSETS` in `platform/quality/audit_repository.mjs`). |
| Not taken from v0.7.1–v0.9.0 | `pulsar-meta` for firmwares without `stat` (#102, #103): the Midi has `stat`, and the fork's deploy scripts (BusyBox-safe since #474) and its Rust installer differ from upstream's Go installer and new `satellite/deploy/station/` layout. Release notes in the HA update entity and the notes/version check before install (#105, #107): notes come from GitHub Releases and `SHA256SUMS`, which the fork's GHCR OCI update source does not publish. The Home Assistant custom integration `custom_components/pulsar`, HACS add-on, `pulsar_alisa` and its music, weather, currency and skill features (#109, #114, #115, #116): a separate HA component, outside the satellite, and the music part targets upstream's Music Assistant setup. Localization of the installer, logs and probes, the language select and the English README (#111, #112, #113): a refactor across every crate the fork has split differently, and this installation is Russian only. English time parsing in `speech_numbers` (#114): the fork does not have that module. |
| Updates | `UPDATE_REPO=ghcr.io/proflyder/pulsar-firmware` (public OCI package in GHCR, published by the monorepo), `auto_update=false` by default. The upstream repository is never an update source. |
| Hardware | Midi remains the tested target. Lite 2 / Mini 2 code is still compiled by upstream but is not part of this profile's acceptance. |

### Difference from upstream #44 (a stop word in the STT text)

Upstream parses the finished STT text: if it holds only stop words, the dialog opened by the wake
word ends and music pauses. The fork has no local action for such a dialog: «Рикардо, стоп» goes to
Home Assistant, which stops the alarm and restores the music (see the «`стоп`» row above). For
dialogs opened by the button, a continuation of the conversation or `start_conversation`, the
upstream behaviour is kept: turn off the timer ring, else cancel the dialog. The decision is
`logic::stt_stop_action`.

The custom detector lives in `satellite/crates/pulsar-audio/ricardo/` and is
linked through a small C ABI. It uses the firmware's `libtflite.so` and the
vendored TensorFlow Lite microfrontend; the model is not committed (see
`satellite/wakewords/README.md`).

### Difference from upstream: the call

Upstream has no call: `Phase` knows only Idle/Listening/Processing/Speaking, there are two output
channels (Music/Announce) and no media transport. The fork adds:

- **`satellite/crates/pulsar-call`** — the outgoing intercom signaling client (Connect JSON,
  `home-proto`), WebRTC on `str0m` (sans-IO: ICE `controlled`, DTLS-SRTP), Opus 48 kHz from the
  firmware build (`@opus`), a 40-100 ms jitter buffer with PLC. The crate knows nothing of HA, the
  ring or the microphone: the controller passes the cleaned VQE stream and gets call events back.
- **`Channel::Call`** in pulsar-playback: a streaming writer with a small buffer, separate from the
  ANNOUNCE policy (no 200 ms prime). Music/Announce are untouched.
- **The controller**: `logic::Phase::Call` and `UiState::Call`, a separate call ring (cyan, running
  dots); on an incoming call it pauses music/Sendspin and turns off the spotters, and restores them at
  the end. Mute (`mic_muted()`) during a call controls the uplink only.
- **Auto-answer**: an incoming call is accepted after `RING_MS` (1.2 s) of ring, with no human action.
  This is a deliberate deviation from the research recommendation "answer only by a human": a call to
  the speaker is an intercom.
- **Privacy**: audio is not recorded, SDP and ICE candidates are not logged; the log holds only state
  transitions. The token is read from a `0600` file and never printed.
- **Off by default**: without `/data/pulsar/intercom_url` and `intercom_token` the service is not
  created and the station behaves as before.

User documentation — `README.md`, «Calling the speaker»; measurements — in
`docs/call-latency-probe.md`, «Results».

## Wake-event recording

The «Рикардо» detector records real triggers, near-misses and reported misses, to count FP per hour
of listening and add hard negatives to training (contract v1, shared with the training tools).

- Directory: `/data/pulsar/wake-events/`. Files `<id>.wav` (PCM16 mono 16 kHz, exactly the
  `VQE_OMNI_WITH_GAIN` the detector hears, without gain) and `<id>.json` (the sidecar); `stats.json`
  holds the counters (rewritten no more than once every 60 s and on daemon stop). `id` =
  `<UTC yyyymmddTHHMMSSZ>-<kind>-<seq>`, `seq` is the run counter.
- Kinds: `hit` is a detector confirmation (3 s before + 1 s after), `near` is a local maximum of the
  mean probability in the 0.5..cutoff band (3 s before the peak + 1 s after, no more than once every
  3 s and not earlier than 2 s after a hit), `miss` is the «Wake: не услышала» button (the last 30 s
  of the ring; the ring is 31 s, ~1 MB).
- The sidecar: `schema`, `id`, `kind`, `utc`, `sample_rate`, `pre_ms`, `post_ms`, `score_peak`,
  `cutoff`, `window`, `model_sha256`, `pulsar_version`, `dry_run`, `outcome`, `stt_text`, `label`,
  `label_source`, `labeled_utc`. `outcome` is filled when the dialog a hit started ends: `answered`,
  `empty_stt`, `cancelled`, `error`, `arbiter_lost`; `dry_run` right at recording time. `stt_text` is
  this dialog's STT_END text. Labels are set only by pulsar: `hit` → `label=true`,
  `label_source=default`, `labeled_utc` = the recording time (a default label, not a confirmation);
  `miss` → `label=missed`, `label_source=user`; the «Wake: ложное срабатывание» button sets
  `label=false`, `label_source=user` on the newest `hit` of the last 10 minutes (if there is none, a
  warning in the log, no files changed).
- The threshold and window come from the model manifest `<stem>.json` next to the `.tflite`
  (`micro.probability_cutoff` in (0,1), `micro.sliding_window_size` 1..50), otherwise 0.9 / 10; the
  source is logged at start (`wake events: … cutoff … window …`).
- Retention: no more than 300 MB or 3000 events. The oldest unlabeled `near` are removed first, then
  unlabeled `hit`, then the oldest of all; labeled ones last.
- `stats.json`: `since_utc`, `listening_seconds` (the time actually fed to the detector, mute
  excluded), `hits`, `near`, `miss`, `dry_run_listening_seconds`, `dropped`, `model_sha256`. The
  counters continue across restarts.

Home Assistant entities (ESPHome):

- button `wake_false_alarm` «Wake: ложное срабатывание»;
- button `wake_missed` «Wake: не услышала»;
- switch `wake_event_recording` «Wake: запись событий» (on by default, `state.conf`
  `wake_event_recording=`);
- switch `wake_dry_run` «Wake: тестовый режим (без ответа)» (off by default, `wake_dry_run=`): a
  confirmed hit is recorded with `outcome=dry_run` but starts no dialog, takes no part in arbitration
  and does not duck music. With recording off a hit still does not answer, but nothing is saved.

Recording works only for the custom «Рикардо» detector (`wake_word=ricardo`); the native spotter does
not record. With the microphone muted the ring is not kept and listening time is not counted. The
processing thread only copies audio into a bounded channel: if the disk falls behind, the window is
lost and raises `dropped`, the microphone is not blocked.

How to pull the files:

```bash
adb -s <serial> pull /data/pulsar/wake-events/ ./wake-events/
# or over ssh:
scp -r root@<ip>:/data/pulsar/wake-events/ ./wake-events/
```

Collecting and labeling these events — `projects/station/tools/wakeword-personalize/README.md`.

## Build

Linux or WSL2 with Bazelisk (Bazel 9.3.2) and a host C/C++ compiler. Zig 0.14.1,
Rust 1.99.1 and the sendspin C/C++ libraries come from the root `MODULE.bazel`:

```bash
bazel test //projects/station/pulsar/satellite/...

# Deployable daemon for one station ABI (glibc 2.36 / 2.23).
bazel build -c opt \
  --platforms=//platform/bazel/zig:armhf_linux \
  --define=pulsar_version="$(node platform/ci/version.mjs --unit pulsar)" \
  //projects/station/pulsar/satellite:station_binary
```

The outputs are `bazel-bin/projects/station/pulsar/satellite/pulsar` (stripped)
and `pulsar.debug` (unstripped; `pulsar` carries a `.gnu_debuglink`), copied by CI to
`satellite/build/<arch>/`. `PULSAR_BUILD_TIME` defaults to `unknown`; the release
workflow passes HEAD's commit date with `--define=pulsar_build_time=...`.
Targets are Linux-only and skipped on macOS.

The active Midi uses the armhf userland (`//platform/bazel/zig:armhf_linux`).

Put the model here before an install:

```bash
cp /path/to/ru_ricardo_mww.tflite satellite/wakewords/
# optional: the manifest with micro.probability_cutoff / micro.sliding_window_size
cp /path/to/ru_ricardo_mww.json satellite/wakewords/
```

`pulsar-install` copies it to `/data/pulsar/wakewords/` with a SHA-256 check. The installer is
the Rust crate `projects/station/pulsar/installer`; upstream installer changes are ported by
hand. Run it from the pulsar directory:
`cd projects/station/pulsar && cargo run -p pulsar-installer -- --list`.
Without the model the daemon starts but logs that the Ricardo detector is
missing; it does not silently fall back to «Алиса».

## Releases and deploy

Pulsar's code and release live in the monorepo `proflyder/monorepo`
(`projects/station/pulsar/`). GitHub Releases and tags in the monorepo are forbidden; the station's
update source is the OCI package `ghcr.io/proflyder/pulsar-firmware`.

CI computes the version, no manual edit needed: `projects/station/pulsar/VERSION` holds only the base
`v0.6`, and the patch = the number of commits touching `projects/station/pulsar/**` in the history of
`HEAD^1` (`platform/ci/version.mjs`). The computed `v0.6.NNN` are newer than the manual `v0.5.10NN`.
A major.minor change is enough to write into `VERSION` as one line.

1. An ordinary PR to `develop`. A separate "bump the version" PR is not needed: a merged Pulsar change
   is itself the release.
2. Every PR touching Pulsar builds a release-shaped artifact: both architectures with the computed
   version (`--define`), the radio `.ybl`, `SHA256SUMS`, a `--version` check under qemu. From this
   repository the PR publishes it as `tree-<git tree hash>` with build provenance and the
   `org.opencontainers.image.version` annotation.
3. A merge PR (squash) runs the `pulsar` unit through `deploy-home` (reusable `_deploy-home.yml` →
   `_native.yml`). `native-release` computes the tree of the deployed commit, checks `tree-<hash>` and
   provenance, takes the version from the artifact annotation and sets it on the same digest
   `ghcr.io/proflyder/pulsar-firmware:<version>` and `:latest` — the bytes that passed PR are not
   rebuilt. If the tree tag is missing or provenance does not match, the job fails: `deploy-home`
   builds and publishes nothing; PR CI must be re-run and the PR re-merged. History is not used for
   native. The version tag is immutable by content: a different digest is refused, the same one is a
   no-op; only `latest` moves.
4. A broken or incomplete release is rebuilt by hand: Actions → «Rebuild and deploy services»
   (`deploy-services.yml`) with the `pulsar` checkbox. This is the only path that builds Pulsar from
   scratch and can replace the published bytes (`replace_artifacts`).
5. The `deploy-station` job waits for approval in the `Station` Environment (required reviewer).
6. After approval the job raises the VPN (the `ci` group), then `hashicorp/vault-action` over GitHub
   OIDC (role `deploy-station`) reads `secret/data/ci/deploy-station` and calls
   `tools/ha_firmware_deploy.py --tag <version>`: HA `homeassistant.update_entity` → the «Firmware»
   entity sees the version → `update.install` → the speaker downloads the layers, checks `SHA256SUMS`
   and `--version`, swaps the binary (the old one stays `.prev`) and restarts. The script waits for
   `installed_version == version` and watches stability for another 90 s; a `supervise.sh` rollback to
   `.prev` or the entity being unavailable for over 30 s fails the job.
7. Check in HA: «Firmware» shows the installed version, the speaker is online; if in doubt, `ctl.sh
   log` on the station.

### The update source — GHCR

The station's updater reads the public OCI artifact `ghcr.io/proflyder/pulsar-firmware` (tag `latest`;
the `org.opencontainers.image.version` annotation, layers `pulsar-<arch>.bin`, `SHA256SUMS`,
`zigbee-*.ybl`) and checks the layer digest, `SHA256SUMS` and `--version`. The monorepo publishes this
package; the constant is `pulsar_update::UPDATE_REPO`.

Firmware older than `v0.5.1007` reads the former GitHub Releases and will not update over HA: on such
a station the binary is installed by hand (`pulsar-install` or replacing `pulsar` + `.prev` and
`ctl.sh restart`).

Re-deploying an already published version — a `workflow_dispatch` for `deploy-home (manual)` with
`units=pulsar`: the `deploy-station` job sets the version from the published `latest` annotation,
building nothing and not overwriting the OCI tag, or a repeat approve of an existing run. If the
version is already installed, the script prints `already installed` and exits successfully.

Rollback through dispatch is **impossible**: the updater offers only newer versions, so an older
version never appears in `latest_version`. Rollback is done on the station: `.prev` (or a backup of
the binary) and `ctl.sh restart`; details and commands are in the monorepo `docs/OPERATIONS.md` (the
station section). After a rollback auto-update will not install the broken version again (the
`update_attempt` marker, which a new version clears only after 5 minutes of uptime).

What must be configured in GitHub (values are not stored in the repository):

- Environment `Station`: a required reviewer;
- its secrets: `VPN_SERVER`, `VPN_CERT_P12_B64`, `VPN_CERT_PASSWORD`, `OPENBAO_ADDR`, and if needed
  `OPENBAO_ROLE` (default `deploy-station`);
- in OpenBao the `deploy-station` role for `auth/github` and the secret
  `secret/data/ci/deploy-station` with keys `ha_url`, `ha_token`, `entity_id` (the entity
  `update.<station>_firmware`).

## Rollback

Keep `/data/pulsar/pulsar.prev`, `state.conf` (compatible with `.prev`) and
`wakewords/ru_ricardo_mww.tflite`; roll back with `ctl.sh rollback`, which returns
Bluetooth to the stock player before `.prev` starts (`docs/bluetooth.md`). The manual
`mv pulsar.prev pulsar && ctl.sh restart` is safe only without a Bluetooth ownership
snapshot (README, «Automatic and manual rollback»). Commands — monorepo `docs/OPERATIONS.md`.
