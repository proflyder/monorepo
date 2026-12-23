# Station hardware

Hardware facts are on the hackalice.me wiki; the pages and model docs are listed in
["Models"](#models), and the selection rule is in [AGENTS.md, "Documentation"](../AGENTS.md#documentation).
What is common to all models is here: the C API of the Yandex libraries, the alsa-lib ABI, RAM and
tmpfs, the stuck dmix lock. Model detection, ABI selection, the boot chain and the `/data/pulsar`
layout are in [development.md, "Install and station"](development.md#install-and-station).

## Models

| Model | Codename | Data | Wiki | Model doc |
|---|---|---|---|---|
| Midi | `cucumber` | maintainer's station | [station-midi](https://hackalice.me/devices/station-midi/) | [midi.md](midi.md) |
| Lite 2 | `plum` | maintainer's station | [station-lite2](https://hackalice.me/devices/station-lite2/) | [lite2.md](lite2.md) |
| Mini 2 | `station-mini2` | contributors: [#9](https://github.com/Morvex885/pulsar/pull/9), speaker from [#38](https://github.com/Morvex885/pulsar/issues/38) | [station-mini2](https://hackalice.me/devices/station-mini2/) | [mini2.md](mini2.md) |
| Mini 3 | `bergamot` | contributor: [#30](https://github.com/Morvex885/pulsar/pull/30) | [station-mini3](https://hackalice.me/devices/station-mini3/) | [mini3.md](mini3.md) |
| Mini | `yandexmini` | contributor: [#35](https://github.com/Morvex885/pulsar/pull/35) | [station-mini](https://hackalice.me/devices/station-mini/) | [mini.md](mini.md) |

Midi and Lite 2 data is authoritative; contributor data is not re-verified.

## Yandex libraries (C API)

The wake word, command spotter and echo cancellation run on proprietary firmware libraries. The
daemon loads them with `dlopen` at run time, and does not copy them into the repository
([AGENTS.md](../AGENTS.md#git), "Git"). The C API was reconstructed by reversing `maind`, and the
signatures the code uses are in
[`../satellite/crates/pulsar-audio/src/engine/`](../satellite/crates/pulsar-audio/src/engine/).

`libyandex_evil.so` is in `/system/vendor/quasar/libs/` together with `libtflite.so` and
`libiconv.so`.

- VQE: `YandexVqeC_Config_CreateFromPreset(preset, &cfg)`,
  `YandexVqeC_Create(cfg, models_dir, 0, nullptr, &vqe)`,
  `YandexVqeC_Process(vqe, mics, nmic * chunk, spk, nspk * chunk)`. Samples are passed as float in
  [-1, 1], interleaved per frame. The input chunk size (`GetInputChunkSize`) and output frame
  (`GetProcessingFrame`) are set by the preset; the per-model values are in the "Audio" section of
  the model docs (["Models"](#models)).
- `YandexVqeC_GetOutputChannelData(vqe, type, idx, &ptr, &n)` always returns "no error". If there is
  no output of that type, the function returns `n == 0`.
- `YandexVqeC_Config_GetOutputChannelCount` takes `(cfg, type, int *out)`. The other `Config_Get*`
  getters return the value directly.
- Spotter: `spotter_create_multichannel(conf, rate, n, types, false, &err)` and
  `spotter_submit_raw_data(sp, s16_interleaved, bytes, &err)`. How many channels each type needs is
  set by the spotter model config (`spotter_conf_get_required_channel_count`). Which VQE output feeds
  each type is below.
- Spotter channels → VQE outputs (`voicetech.AudioInputChannelType`, the `AUDIO_INPUT_CHANNEL_TYPE_*`
  names in `libyandex_evil.so`) is a library contract, shared across models. The table was
  reconstructed by reversing maind's converters (`toSpotterChannelType`,
  [#60](https://github.com/Morvex885/pulsar/pull/60)); the spotter channel flag names in the library
  match it in meaning. Numbers 2, 6, 8 are verified; 3, 5, 7 follow the enum name order (inference).

  | Type | Flag in the model's `flags.txt` | VQE output |
  |---|---|---|
  | 0 | main (`omni-channel`) | 6 `VQE_OMNI` |
  | 1 | `beamforming-channels` | 7 `VQE_BEAMFORMING` |
  | 2 | `feedback-channel` | 5 `RAW_FEEDBACK_SYNC` |
  | 3 | `bnr-channel` | 8 `VQE_BACKGROUND_NOISE_REDUCER` |
  | 4 | `raw-mic-channels`, `freq-filter-audio-channel raw-mic` | 2 `RAW_MAIN_MIC_SYNC` |
  | 5 | — | 3 `RAW_AUXILIARY_MIC_SYNC` |

  Types 3 and 4 are confirmed by the "flag — requested type" pairs of `alisa` on Midi and Lite 2; the
  other flags are by name. pulsar's former `[9,2,6]` layout came from a maind list with the old
  numbering and fed the wake spotter the gained channel instead of BNR. The command model works only
  with `VQE_OMNI` (10/14 synthetic commands against 0/14 on the channel after AGC). If a VQE preset
  lacks a table output, the spotter falls back to the former layout with a log warning; without its
  outputs either, the spotter turns off with an error.
- The stock main channel is `vqe_0` (output 6): in `quasar.cfg` it is
  `audiod.audioDevice.mainChannel` (the SpeechKit recognition channel: in `maind`,
  `NSpeechKit::AudioStreamProcess::setMainChannelName`), `audiosender.spotterChannelName` and
  `audiosender.playerChannelName`. `vqe_gain` (output 9 = output 6 x the preset's
  `omniChannelGainCoefficient`; on `cucumber` and `plum`, 50 by the sample ratio of outputs 9 and 6;
  the preset AGC is off) is calls only (`phone_calls.*.channel`) and is not in
  `audiosender.availableChannels`. So it is in the `quasar.cfg` of Midi, Lite 2, Mini, Mini 2 and
  Station 2; `bergamot` and `pickle` were not examined. The `vqe_0` level differs by model: on the
  Mini it is about −45 dBFS on background and −20 dBFS on speech, without saturation
  ([mini.md, "Audio"](mini.md#audio)), while the gained output clips there. So HA and the pre-roll
  receive `VQE_OMNI`, and the "Microphone gain" setting (0-40 dB) restores the level: the default
  34 dB is the gained channel's former level, so an update does not change the audio going to STT. On
  Mini 1, where the gained channel clips, set 0.
- Spotter events (`event_id_to_str`): 2 and 5 are triggers (`CONFIRMATION_1ST_STAGE` and `_2ND_STAGE`),
  3 is `1ST_STAGE_HIT` (the verifier waits for more data), 6 is a second-stage rejection. The spotter
  confirms the word a few chunks after it ended. Per the `frontend_probe` measurement of 2026-10-28,
  both Lite 2 models and "Yandex" on the Midi do not emit event 3 (they confirm with event 2), while
  "Alisa" on the Midi has event 3 in the same chunk as 5. How to measure the pre-roll is in
  [voice.md, "Pre-roll: measurement method"](voice.md#pre-roll-measurement-method).
- `libquasar_gstreamer.so` is GStreamer 1.14.5 from the firmware, also loaded with `dlopen`. On a
  PLAYING → PAUSED transition its alsasink does `snd_pcm_drop`: on the Midi every pause ate about
  200 ms of the answer. With `sync=true` late samples are dropped. The Midi build exports neither the
  appsink API nor `gst_buffer_map`; `parse_launch`, `g_object_get` / `g_object_set` and
  `gst_bin_get_by_name` are on all models.

## alsa-lib: versioned and unversioned

alsa-lib on the Midi's armhf images is versioned (ALSA_0.9 + ALSA_0.9.0rc4). There the plain names of
the `snd_pcm_hw_params_*` functions (get and `set_*_near`) can bind to the ALSA_0.9 compat entries,
which take values instead of pointers: period and buffer read as 0, and the wake word fails. The
current ABI is available under the `__snd_pcm_hw_params_*` aliases. The Lite 2's unversioned library
has no such aliases, and the current ABI there is under the plain names.

## RAM and tmpfs

`/tmp` on the stations is tmpfs: test files in it use RAM.

| Model | RAM (MemTotal) | Source |
|---|---|---|
| Midi | ~974 MiB | wiki (MemTotal 997788 kB) |
| Lite 2 | ~237 MiB | maintainer |
| Mini 2 | ~238 MiB | wiki (MemTotal 243996 kB) |
| Mini 3 | ~238 MiB | wiki (MemTotal 243908 kB) |
| Mini | ~236 MiB, tmpfs ~118 MiB | wiki (MemTotal 242028 kB); tmpfs — #35 |

## Stuck dmix lock

A stuck dmix lock: if a process is killed during playback, every later player is silent until the
lock is cleared (`supervise.sh` clears it before each daemon start), otherwise until a reboot. The
cause is the dmix of the firmware's alsa-lib: the shm segment stays with a client count that nobody
will decrement again. The clearing is `clear_dmix` in
[`../satellite/deploy/supervise.sh`](../satellite/deploy/supervise.sh): it removes a segment only when
no process is attached to it, and the semaphore only when no segment is in use.

IPC keys:

- the firmware's `speakers` (Midi, Lite 2) and the Mini 3's `dmix_speakers` (`ipc_key 1024`): shm
  0x400, 0x401 (the mixing buffer), semaphore 0x400;
- the Mini's `minidmix` (`ipc_key 2277` in [`../satellite/deploy/asound.conf`](../satellite/deploy/asound.conf)):
  shm 0x8e5, 0x8e6, semaphore 0x8e5;
- the Mini 2's `dmix_spk_plug`: the key is not verified.

By hand the lock is cleared with `ipcrm -M 0x400 -M 0x401 -S 0x400` (on the Mini,
`ipcrm -M 0x8e5 -M 0x8e6 -S 0x8e5`), and only if `ipcs -m` shows nattch 0 on both segments.
