# STA4. Station controller

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Read-only audit of `develop` at `db64ffd4`. Paths are relative to `projects/station/pulsar/satellite/`, except those starting with `docs/` or `README.md`, which are relative to `projects/station/pulsar/`.

## STA4-08. A paused HA timer can stay on the clock after a missed event

- P3, bug, size S
- Where: `crates/pulsar/src/controller/timers.rs`
- Problem: Timers change only on HA timer events. If HA cancels or finishes a paused timer while the link is down, the timer stays on the clock until Pulsar restarts. A running timer rings on its own 5 s after its end.
- Fix: drop timers HA does not report after a reconnect. S.
- Open because: it needs a check of what HA sends to a satellite after a reconnect. If HA does not repeat its timers, this fix would drop valid ones.

## STA4-12. The voice and architecture docs describe older code

- P3, docs, size S
- Where: `docs/voice.md:74`, `docs/architecture.md:105`, `docs/architecture.md:206`, `docs/architecture.md:229`, `docs/architecture.md:329`, `README.md`
- Problem:
  - `voice.md` lists `alisa` and `yandex` as wake ids and leaves out `ricardo`; the README does the same for activation phrases.
  - `architecture.md` names `arb_audio`, which no longer exists, and says `spawn` returns `Result<_, String>`, while services return typed errors.
  - It gives the `persist_now()` rule for new keys twice, and its list of settings saved at once lacks Bluetooth, wake recording and dry run.
  - The README entity table lacks "Thinking sound", "Voice color" and the wake event entities.
- Problem: 
- Fix: correct these places and remove the duplicate rule. S.

## STA4-13. State that is derived in many places, and contracts kept as strings and positional flags

- P3, design, size M
- Where: `crates/pulsar/src/controller/voice.rs`, `media.rs`, `logic.rs`, `session.rs`, `call.rs`
- Problem: `update_commands` also starts and stops the 10 minute resume window. Every end of a Sendspin stream counts as a pause. `music_resume` ignores a refusal, and «назад» shows its animation even when Home Assistant is not connected. `want_duck` and `want_volume_click` take rows of booleans, and button event names are plain strings in three files. All stage timings of a dialog are dropped when `IntentEnd` does not arrive.
- Evidence: reported by the workers who changed this code for #626 and #627; found by reading, `plausible`
- Fix: Compute commands from state at the end of event handling, next to `settle_audio`; use a struct for duck reasons and an enum for button events; return the result of a resume and hand a refusal to Home Assistant as for «назад». M
