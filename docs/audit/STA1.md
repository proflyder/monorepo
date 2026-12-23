# STA1. Station audio and media

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths starting with `crates/` are relative to

## STA1-01. One lost call packet plays 120 ms of audio instead of 20 ms

- P2, bug, size S
- Where: `crates/pulsar-call/src/ffi.rs:140`, `crates/pulsar-call/src/ffi.rs:149`, `crates/pulsar-playback/src/call.rs:30`
- Problem: `decode_fec` passes `MAX_FRAME` (5760 samples) as `frame_size`. With `decode_fec=1` libopus fills the whole requested length, so a single lost 20 ms packet yields 100 ms of concealment plus 20 ms of recovered speech. The result equals the full 120 ms capacity of the `CallOut` queue, so `CallOut::write` also throws away all speech still queued. On lossy Wi-Fi every isolated loss becomes an audible gap and adds delay.
- Fix: pass the missing duration (`FRAME`, 960) when `fec` is true, and add a codec test that one loss gives 960 samples. S.

## STA1-02. The call signalling reconnect delay never returns to 1 s

- P2, bug, size S
- Where: `crates/pulsar-call/src/service.rs:140`, `crates/pulsar-call/src/service.rs:157`
- Problem: `backoff` doubles after every session end and is never reset, however long the session was healthy. After five disconnects in the life of the daemon (for example five intercom deploys), each later one leaves the speaker offline for 30 s. Calls started in that window fail with `UNAVAILABLE`.
- Fix: reset the delay once `watch()` has opened or the session has lived for some time. S.

## STA1-03. Call RPCs have no timeout and block the media loop and the hangup

- P2, bug, size S
- Where: `crates/pulsar-call/src/signaling.rs:53`, `crates/pulsar-call/src/service.rs:173`, `crates/pulsar-call/src/service.rs:182`
- Problem: `answer`, `hangup`, `send_sdp` and `send_ice_end` are awaited inside the loop that also drives RTP. The client sets no default timeout, unlike the scheduler and scenario clients. If the home server stops answering during a call and the user presses the action button, `Hangup` runs before `Emit(Ended)`: the audio stops, but music stays paused and wake detection stays off until the TCP attempt gives up, which can take minutes.
- Fix: put a few seconds of timeout on each unary call (a client-wide default would also cut the long `Watch` stream), and emit `Ended` and tear media down before sending the hangup. S.

## STA1-04. A media disconnect noticed while sending microphone audio is lost

- P2, bug, size S
- Where: `crates/pulsar-call/src/service.rs:416`, `crates/pulsar-call/src/service.rs:427`
- Problem: `Media::uplink` advances the RTC clock and then discards everything `drain()` returns, including `PeerOutput::Disconnected`. Uplink runs about every 32 ms and the ticker every 20 ms, so the ICE timeout can fire in either. If it fires in `uplink`, `drive()` never sees the event, the station does not end the call, and it stays silent with wake detection off until the server or the phone ends it.
- Fix: have `uplink` handle the drained outputs through the same code as `drive` and return the same "lost" result. S.

## STA1-05. If answering fails, the server is not told and the phone keeps ringing

- P3, bug, size S
- Where: `crates/pulsar-call/src/service.rs:173`, `crates/pulsar-call/src/service.rs:175`
- Problem: when `Answer` returns an error, the actions from `machine.media_failed()` are dropped, including `Hangup(Unreachable)`. The station goes idle while the server keeps the call for up to 30 s (ringing) or 20 s (connecting), and new calls get `busy`.
- Fix: run the returned actions instead of repeating part of them by hand. S.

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
- Where: `projects/station/pulsar/docs/architecture.md:383`, `projects/station/pulsar/docs/architecture.md:356`, `projects/station/pulsar/docs/architecture.md:38`, `projects/station/pulsar/RICARDO.md:44`, `projects/station/pulsar/docs/call-latency-probe.md:282`
- Problem:
  - `architecture.md` says each PCM open sets `aux_amp` to 1 and clears `SPK mute`. The code writes only `amp_table`, as `mini.md` says.
  - It names `pcm_out.rs`, which does not exist, and sends the reader to module docs of `timers.rs`, `settings.rs` and `pulsar-zigbee/src/lib.rs` (lines 38, 124, 204, 479), which have none since comments were removed.
  - `RICARDO.md` says the station runs v28 through `wakeword-personal.json`; since 2026-12-18 that profile is v32 (`docs/WAKE-WORD.md`, `docs/STATE.md`).
  - `call-latency-probe.md` gives a 30 ms call buffer; the code uses 50 ms.
- Problem: 
- Fix: correct the amplifier paragraph, the file name and the buffer value, replace the module-doc links with the facts, and link to `WAKE-WORD.md` instead of repeating the version. S.
