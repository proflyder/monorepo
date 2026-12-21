# Mini 3 (`bergamot`)

Contributor data, not re-verified: PR [#30](https://github.com/Morvex885/pulsar/pull/30)
(andytrofimov). Status: experimental. Hardware is on the
[wiki](https://hackalice.me/devices/station-mini3/); only what it lacks is here
([AGENTS.md, "Documentation"](../AGENTS.md#documentation)).

Two speakers with firmware `0.369.1.50.4794652521.20261021.117` were examined; both matched on the
SHA256 of `libyandex_evil.so`, `libtflite.so`, `quasar.cfg` and `asound.conf`.

## Userland and storage

The loader is `/lib/ld-linux-armhf.so.3`. The armhf build (target glibc 2.23, like the Mini) ran:
`frontend_probe` from `504830d` ([#30](https://github.com/Morvex885/pulsar/pull/30)).

## Audio

- Raw capture `hw:0,1` (#30, test tones 731/1237/2017 Hz): channels 0/1/2 are three different
  microphone signals (RMS 10.3/11.6/12.5 dB above the pauses), 6 is the speaker reference (zeros in
  the pauses), 7 nearly duplicates 6, and 4/5 have no tones after the start transient. The
  `multi_capture` `bindings` in `/etc/asound.conf`: 0→0, 1→1, 2→2, 3→6.
- VQE: the `bergamot` preset: 768 capture frames @ 48 kHz → 256 samples @ 16 kHz, 16 ms.
- Volume: `Master` mono; the stock config map is 0→0, 1→33, 20→255.
- Pre-roll (measurement #30): "Alisa" — 6 triggers, all on event 2; `speech_end` 3, 5, 3, 1, 4, 4
  chunks of 16 ms at pre-roll 6; level −62.0…−66.2 dB.

## Buttons and microphones

The microphone-off switch's initial state is read.

## Verified

On one of the two speakers (#30):

- The ALSA ABI probe (`alsa_abi_probe`) passed (`alias=yes`).
- Front-end: over 20 s, 1248 audio blocks of 256 samples, 624 music frames, 0 losses; music frames
  at 31.23 per second. Per #30: over 18 s, 1123 VQE chunks, 1122 audio blocks, 561 music frames, 0
  losses; over 65 s, 4061 chunks, 0 losses.
- HA connected over the ESPHome API with automatic Noise key provisioning. TTS through HA reaches
  EOS.
- A Music Assistant queue plays through Sendspin FLAC 48 kHz stereo → ALSA `speakers`: 60.5 s
  written to the device, 0 xruns, including with HA TTS over the music. Pause and resume, volume and
  stop checked through Music Assistant; after a Music Assistant server restart the reconnection
  happened automatically.
- Earcons `common/spotter_start.mp3`, `common/volume_sound.mp3`, `common/timer.wav` pass
  `PLAYING → EOS → Done(ok=true)` with no GStreamer errors.

This is not an acoustic measurement of AEC or speech recognition.

## Not verified

- AEC during music and an answer (comparing the raw microphone signals with the VQE output).
- Long capture and VQE operation (runs up to 65 s without loss do not prove day-long stability).
- Ring colors and zone order.
- The physical action and volume buttons and the microphone-off switch, including starting with the
  microphones off.
- The stock firmware init script (not written into the boot chain).
- The clock, its brightness and the light sensor; the clockless variant.
- Pre-roll: "Yandex" not measured; the "Alisa" value is not accepted through HA (no wake word in the
  STT text, the command start not trimmed).
- Earcons `common/spotter_cancel.mp3` and `ru-RU/playback_error.mp3` in the pulsar log (the MP3
  decoder is confirmed, the presence of `playback_error.mp3` on the station is not).
- Install via `pulsar-install` end to end and autostart after a reboot.
