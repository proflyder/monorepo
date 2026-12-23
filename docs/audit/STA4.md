# STA4. Station controller

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Read-only audit of `develop` at `db64ffd4`. Paths are relative to `projects/station/pulsar/satellite/`, except those starting with `docs/` or `README.md`, which are relative to `projects/station/pulsar/`.

## STA4-08. A paused HA timer can stay on the clock after a missed event

- P3, bug, size S
- Where: `crates/pulsar/src/controller/timers.rs`
- Problem: Timers change only on HA timer events. If HA cancels or finishes a paused timer while the link is down, the timer stays on the clock until Pulsar restarts. A running timer rings on its own 5 s after its end.
- Fix: drop timers HA does not report after a reconnect. S.
- Open because: it needs a check of what HA sends to a satellite after a reconnect. If HA does not repeat its timers, this fix would drop valid ones.

## STA4-13. A refused resume stays silent, and any end of a Sendspin stream counts as a pause

- P3, design, size S
- Where: `crates/pulsar/src/controller/voice.rs`, `crates/pulsar/src/controller/session.rs`
- Problem: When the Sendspin server refuses to resume, the station only writes a warning to the log, while a refused «назад» (previous) goes to Home Assistant. A stream that ended because the queue ran out also opens the 10 minute window for «продолжи» (resume).
- Fix: Add a `voice_resume` event with a Home Assistant automation like `station_voice_previous`, and take the reason of the stream end from Sendspin. S.
- Open because: the first part needs the Home Assistant configuration to change together with the station, and the Sendspin client does not report why a stream ended.
