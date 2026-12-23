# Voice

Here: the external behaviour of the HA voice assistant (ESPHome) and the stock maind that pulsar
relies on, the wake-word arbitration protocol between stations and the pre-roll measurement method.
pulsar's own behaviour is not here: code behaviour is in the code, reasons in the docs. Ports and
test mode are in ["Ports and test mode"](architecture.md#ports-and-test-mode).

## HA voice assistant (ESPHome)

- The pipeline events carry no run id. If our new `voice_request_start` replaces a running run
  (barge-in), HA first sends the replaced run's remaining events, including its RUN_END, and only
  then the new run's RUN_START. A RUN_END before RUN_START, with no run being replaced, means HA
  ended our request without starting it (this happens when HA captures the wake word for an
  automation that waits on it).
- ESPHome forwards INTENT_PROGRESS once, when TTS streaming begins. Nothing arrives between
  INTENT_START and INTENT_END, and an agent (an LLM with tool calls) can think for a minute or more.
- The command end, when HA looks for it, is decided by `VoiceCommandSegmenter`
  (`assist_pipeline/vad.py`): STT_VAD_START comes no earlier than 0.3 s of speech, and 15 s of audio
  after STT start HA sends STT_VAD_END itself, even if no speech began; without speech STT usually
  ends with the error `stt-no-text-recognized`. Recognizers that decide the phrase end themselves
  (`requires_external_vad=False`: HA Cloud STT v2 from Labs, Wyoming ASR per the service flag) do not
  send STT_VAD_START at all, and STT_VAD_END only after a result. STT_START reaches ESPHome with no
  data, so it does not tell which VAD is working in the run.
- The assist satellite in HA stays "responding" from the run's TTS_START until
  VoiceAssistantAnnounceFinished, even if nothing played on the station. HA applies AnnounceFinished
  by forcing idle, so a report arriving after the next `voice_request_start` would reset the new
  dialog.
- HA accepts one wake-word phrase in 2 s across all satellites: the first wins, the rest get the
  pipeline error `duplicate_wake_up_detected`.
- HA does not cut the wake word from the STT text: if the word reached the audio, the agents get
  "Alisa, turn on the light". So the pre-roll is taken with an undershoot (see
  ["Pre-roll: measurement method"](#pre-roll-measurement-method)).
- HA and the pre-roll receive the stock main recognition channel `VQE_OMNI` (output 6), not the
  gained `VQE_OMNI_WITH_GAIN`: that is the audio the stock feeds SpeechKit
  ([hardware.md, "Yandex libraries (C API)"](hardware.md#yandex-libraries-c-api)). The level is set
  by the station: HA does not level the stream itself (the ESPHome satellite's `auto_gain` and
  `volume_multiplier` do not reach the pipeline through 2026.11.1,
  [home-assistant/core#191060](https://github.com/home-assistant/core/issues/191060)). The
  "Microphone gain" setting (0-40 dB) multiplies the samples before sending; the default 34 dB is the
  former level on Midi and Lite 2 (output 9 = output 6 x 50), so an update does not change the STT
  stream. On Mini 1 the former gained channel clipped — set 0 there. A gain change clears the
  pre-roll; the spotters and arbitration level do not change. On live-speech recordings
  `faster-whisper` recognized every tested phrase the same at 0 and +34 dB.

## Stock maind

### Command spotter

Observations from the maind log on a Midi, firmware 0.351:

- maind stops the command spotter on the wake word (`stopCommandSpotter reason: external`) and starts
  it again when Alisa returns to IDLE and nothing is playing (`startCommandSpotter … reason:
  aliceStateChanged`). Commands inside a dialog the stock leaves to the cloud.
- "стоп", "хватит" and "пауза" are one action over music in the stock ("Stop / pause" in Yandex's
  command reference). These are functional Russian command phrases.
- On "Alisa, тише" during an answer the command word can be recognized after the wake word: on the
  Midi it came 53 ms later, when barge-in had already cut the answer.

### Volume sound (SimpleVolumeTonePlayer)

maind plays the volume sound (sound 45, SimpleVolumeTonePlayer) on every volume change except
changes from its muted sources `other` (app, remote) and `smart_tts` (smart volume).

## Arbitration between stations

The protocol is shared across all stations and versions: the window, decision rules and wake level
must match everywhere, or stations reach different outcomes. Implementation:
[`pulsar-arbiter/src/`](../satellite/crates/pulsar-arbiter/src/).

- Every station that hears the wake word sends a claim: one ASCII line
  `pulsar-wake/1 <name> <wake> <busy> <level>` in a UDP broadcast to `255.255.255.255:6054`, three
  copies 40 ms apart (a Wi-Fi broadcast goes without ACK or retries).
  - `<name>` is the ESPHome device name (for example `yandex-midi-xxxxxx`);
  - `<wake>` is the wake-word model id (`ricardo`, `alisa`, `yandex`);
  - `<busy>` is `1` if the station is busy (speaking, playing an announcement, ringing a timer),
    else `0`;
  - `<level>` is the [wake level](#wake-level) in `%.1f` format.

  Field and length limits match the former C++ arbiter's `sscanf`: at most 127 bytes per datagram, 31
  for `<name>` and 15 for `<wake>`; a claim with a level outside −100…0 is dropped. The golden cases
  are in `satellite/crates/pulsar-arbiter/tests/golden/arbiter.txt`.
- The decision is made 250 ms after one's own claim. Claims with the same `<wake>` received no
  earlier than 500 ms before ours count: another station may confirm the word before us.
- A claim received more than 250 ms before ours wins at once: its station has already decided and is
  answering. If there are several, the best is chosen by the order below.
- Otherwise the best claim in the window wins, one's own included: a busy station beats a free one,
  then a higher level, then the larger station name (byte-wise string comparison).

### Wake level

The level is computed from the VQE `VQE_OMNI` output (after echo cancellation, no AGC) at 16 kHz:

- blocks of 512 samples (32 ms) regardless of the model's VQE chunk size; the mean square per block;
- the window is the last 47 blocks (about 1.5 s);
- the level = 10·log10(mean of the window's 8 largest values) in dBFS, clamped to −100…0 and rounded
  to 0.1 dB. −100 means no data.

Rounding to 0.1 dB is needed so a station compares the same number its peers receive as the `%.1f`
text. A claim with a level outside −100…0 is not accepted. Code: `level_db` and
`LevelDb::from_mean_square` in
[`pulsar-dsp/src/level.rs`](../satellite/crates/pulsar-dsp/src/level.rs) is the single rounding point.
Why this VQE output was chosen is explained in the docs near
[`pulsar-audio/src/frontend/mod.rs`](../satellite/crates/pulsar-audio/src/frontend/mod.rs).

## Pre-roll: measurement method

The spotter confirms the word later than it ended (see
["Yandex libraries (C API)"](hardware.md#yandex-libraries-c-api)). The pre-roll is the audio from the
word's end to the confirming chunk.

1. Measurement: `frontend_probe` on the station, one talker at 1-2 m, separate words for each
   wake-word model. Each trigger prints a `wake timing:` line; the field meanings are in the code
   around `first_stage_age` (`Processing`), `LevelHistory::speech_end`, `preroll_chunks` and `Chunks`
   in `frontend/processing.rs`.
2. The value is taken with an undershoot so the word itself does not reach STT (HA does not cut it,
   see ["HA voice assistant (ESPHome)"](#ha-voice-assistant-esphome)). If the words are clearly above
   the noise floor (Lite 2), take the shortest measurement over the loud words. If the words are at
   the noise floor (Midi), the word end is found unreliably, so take a typical value.
3. The final check is acceptance through HA: no wake word in the STT text, and the command start not
   trimmed.

The per-model values and measurement notes are recorded near `*_PREROLL` in
[`pulsar-model/src/profile.rs`](../satellite/crates/pulsar-model/src/profile.rs). Mini 3 is in
[mini3.md](mini3.md).
