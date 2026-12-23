# STA1. Station audio and media

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths starting with `crates/` are relative to

## STA1-06. One detector error turns off the custom wake word until restart

- P3, design, size M
- Where: `crates/pulsar-audio/src/frontend/processing.rs:242`, `crates/pulsar-audio/src/frontend/processing.rs:257`
- Problem: any error from `detector.feed` sets `custom_failed`, and nothing clears it. The speaker then ignores its wake word, with one log line as the only sign. `RICARDO.md` and `architecture.md` describe this only for a missing model.
- Evidence: the latch is confirmed by reading; that a loaded model fails at run time is plausible, no such failure was found.
- Fix: recreate or reset the detector with a delay (`RicardoWake::reset` exists and is unused), and export the failed state as a metric. M.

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
