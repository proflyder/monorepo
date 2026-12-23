# STA1. Station audio and media

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths starting with `crates/` are relative to

## STA1-06. One detector error turns off the custom wake word until restart

- P3, design, size M
- Where: `crates/pulsar-audio/src/frontend/processing.rs:242`, `crates/pulsar-audio/src/frontend/processing.rs:257`
- Problem: any error from `detector.feed` sets `custom_failed`, and nothing clears it. The speaker then ignores its wake word, with one log line as the only sign. `RICARDO.md` and `architecture.md` describe this only for a missing model.
- Evidence: the latch is confirmed by reading; that a loaded model fails at run time is plausible, no such failure was found.
- Fix: recreate or reset the detector with a delay (`RicardoWake::reset` exists and is unused), and export the failed state as a metric. M.
