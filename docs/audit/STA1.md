# STA1. Station audio and media

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths starting with `crates/` are relative to

## STA1-06. One detector error turns off the custom wake word until restart

- P3, design, size M
- Where: `crates/pulsar-audio/src/frontend/processing.rs:242`, `crates/pulsar-audio/src/frontend/processing.rs:257`
- Problem: any error from `detector.feed` sets `custom_failed`, and nothing clears it. The speaker then ignores its wake word, with one log line as the only sign. `RICARDO.md` and `architecture.md` describe this only for a missing model.
- Evidence: the latch is confirmed by reading; that a loaded model fails at run time is plausible, no such failure was found.
- Fix: recreate or reset the detector with a delay (`RicardoWake::reset` exists and is unused), and export the failed state as a metric. M.

## STA1-07. Call underruns are missing from the metric, and two playback log values are wrong

- P3, bug, size S
- Where: `crates/pulsar-playback/src/call.rs:232`, `crates/pulsar-playback/src/call.rs:281`, `crates/pulsar-playback/src/call.rs:291`, `crates/pulsar-playback/src/stats.rs:131`
- Problem: `pulsar_call_underrun_total` and `xrun` grow only on a write error, but the writer calls `avail()` before every write, so an underrun is normally seen and recovered there and counts only as a general ALSA xrun. The debug line computes `written_frames * 1000` in `u32`, which wraps after 89 s of audio. `Stats` prints `min 44739242.6` ms when no delay was measured in the interval, and a unit test asserts that number.
- Fix: count xruns in `handle`, use `played_ms()` in the log line, and omit min/max when there was no sample. S.

## STA1-08. Several tests cannot fail when the code breaks

- P3, tests, size M
- Where: `crates/pulsar-playback/src/call.rs:372`, `crates/pulsar-call/src/service.rs:765`, `crates/pulsar-call/src/jitter.rs:297`, `crates/pulsar-call/src/codec.rs:110`
- Problem: `a_mono_sample_is_written_to_both_channels` builds the stereo buffer inside the test and never calls the writer. `the_fake_downlink_records_pcm_and_flushes` tests only the fake. `a_starved_stream_stops_after_the_giveup_window` passes without the give-up branch, because an empty buffer returns `None` either way. `a_constant_signal_stays_constant_through_the_upsampler` discards every frame and checks only the leftover length. The call writer loop itself has no test, because it takes the concrete `AlsaDevice`.
- Fix: make `writer` generic over `PcmDevice` and test it with `FakeDevice`, assert sample values in the upsampler test, and delete the fake's test. M.

## STA1-09. Unused code, including a speaker "unmute" that would mute

- P3, dead-code, size S
- Where: `crates/pulsar-alsa/src/lib.rs:372`, `crates/pulsar-model/src/profile.rs:30`, `crates/pulsar-model/src/profile.rs:167`, `crates/pulsar-alsa/src/lib.rs:19`, `crates/pulsar-media/src/player.rs:63`, `crates/pulsar-sendspin/src/sink.rs:108`, `crates/pulsar-call/src/service.rs:435`
- Problem: `spk_mute_ctl` is `None` in all five profiles, yet it passes through three crates; its only action writes 1 to `SPK mute`, which `docs/mini.md` says mutes the speaker. Also unused: `pulsar_alsa::load`, `pulsar_media::try_spawn`, `Sink::accepts_audio` (kept by `allow(dead_code)`), and `PrerollRule::FirstStage` outside tests. `GetIceConfig` is requested on every reconnect only to log the number of servers.
- Fix: delete them. S.

## STA1-10. Pulsar docs contradict the code in several places

- P3, docs, size S
- Where: `projects/station/pulsar/docs/architecture.md:383`, `projects/station/pulsar/docs/architecture.md:356`, `projects/station/pulsar/RICARDO.md:44`, `projects/station/pulsar/docs/call-latency-probe.md:282`
- Problem:
  - `architecture.md` says each PCM open sets `aux_amp` to 1 and clears `SPK mute`. The code writes only `amp_table`, as `mini.md` says.
  - It names `pcm_out.rs`, which does not exist.
  - `RICARDO.md` says the station runs v28 through `wakeword-personal.json`; since 2026-12-18 that profile is v32 (`docs/WAKE-WORD.md`, `docs/STATE.md`).
  - `call-latency-probe.md` gives a 30 ms call buffer; the code uses 50 ms.
- Problem: 
- Fix: correct the amplifier paragraph, the file name and the buffer value, and link to `WAKE-WORD.md` instead of repeating the version. S.
