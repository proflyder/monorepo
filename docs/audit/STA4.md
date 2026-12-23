# STA4. Station controller

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Read-only audit of `develop` at `db64ffd4`. Paths are relative to `projects/station/pulsar/satellite/`, except those starting with `docs/` or `README.md`, which are relative to `projects/station/pulsar/`.

## STA4-05. Auto update can restart the speaker during a call

- P3, bug, size S
- Where: `crates/pulsar/src/controller/entities.rs:737`, `crates/pulsar/src/controller/logic.rs:407`
- Problem: The idle check gets `self.session.phase()`, which does not know about calls, instead of `self.phase()`. A call pauses the music, so the speaker looks idle and the update may install and restart. A track that is still loading also counts as idle.
- Fix: pass `self.phase()` and treat `Loading` as playing. S.

## STA4-06. A failed manual retry forgets that a release was rolled back

- P3, bug, size S
- Where: `crates/pulsar/src/controller/entities.rs:781`, `crates/pulsar/src/controller/entities.rs:854`, `crates/pulsar/src/controller/mod.rs:579`
- Problem: `update_attempt` marks the release that was rolled back so that auto update skips it. A manual retry of the same release that fails with a temporary error, such as a broken download, clears the marker. Auto update may then install the broken release again, although the README says it will not.
- Fix: keep the previous marker during the install and restore it when the install did not happen. S.

## STA4-07. A read error on `state.conf` silently resets all settings

- P3, bug, size S
- Where: `crates/pulsar/src/settings.rs:171`, `crates/pulsar/src/settings.rs:354`
- Problem: `Settings::load` returns false on any error and `Store::load` ignores it. An I/O or permission error therefore looks like a first start: defaults apply (microphone mute off, default volume) with no log line, and the next save overwrites the old file.
- Fix: treat only `NotFound` as a first start. For other errors, write an error to the log and copy the old file aside before the first save. S.

## STA4-08. HA timers are not cleared when the link to HA is lost

- P3, bug, size M
- Where: `crates/pulsar/src/controller/timers.rs`, `crates/pulsar/src/controller/voice.rs:90`, `crates/pulsar/src/controller/logic.rs:195`
- Problem: Timers change only on HA timer events; neither `voice_link_lost` nor a new connection touches them. If the final event is missed, a paused timer stays on the clock until Pulsar restarts, and a running one ends without a ring although the speaker knows its end time.
- Evidence: plausible. The station side is confirmed by reading; what HA sends after a reconnect was not checked. Home phrases for timers go to the scheduler, so this affects only HA Assist timers.
- Fix: ring a running timer locally at its known end if the link is down, and drop timers HA does not report after a reconnect. M.

## STA4-09. Media announcements are counted as finished but never as started

- P3, bug, size S
- Where: `crates/pulsar/src/controller/media.rs:221`, `crates/pulsar/src/controller/voice.rs:27`, `crates/pulsar/src/controller/voice.rs:32`
- Problem: `MediaAnnounce` starts playback directly and skips `play_announce`, the only place that counts a start. Its end is counted, so the finished counter grows faster than the started one.
- Fix: start it through `play_announce` and include `MediaAnnounce` in the counted kinds. S.

## STA4-10. The local stop phrase does not know the wake word «Рикардо» (Ricardo)

- P3, bug, size S
- Where: `crates/pulsar/src/controller/logic.rs:241`, `crates/pulsar/src/controller/logic.rs:253`
- Problem: `stt_stop` skips a leading «Алиса» or «Яндекс» (Alisa, Yandex), but not «Рикардо». In a dialog opened by the button, «Рикардо, стоп» (Ricardo, stop) goes to HA instead of cancelling locally, unless the wake detector hears the name first. The neighbouring `stt_bluetooth` has its own copy of the tokeniser and does skip it.
- Fix: use one tokeniser and one list of names for both functions, and add the test case. S.

## STA4-11. Parameters, results and dependencies that nothing uses

- P3, dead-code, size S
- Where: `crates/pulsar/src/controller/logic.rs:306`, `crates/pulsar/src/controller/voice.rs:862`, `crates/pulsar/src/controller/mod.rs:59`, `crates/pulsar/src/main.rs:102`, `crates/pulsar-arbiter/Cargo.toml`, `crates/pulsar-arbiter/BUILD.bazel:20`, `crates/pulsar-dsp/src/level.rs:104`
- Problem:
  - `command_allowed` takes `wake` and `in_dialog`, which are always false in production; only tests pass true.
  - `run()` returns an `ExitReason`, but `main` ignores it.
  - `pulsar-arbiter` declares `pulsar-mdns` and `tracing-subscriber`, and its `PROBE_DEPS` list in `BUILD.bazel` has no user.
  - `LevelHistory::values()` is called only from tests.
- Problem: 
- Fix: delete them; log the exit reason or return nothing. S.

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
