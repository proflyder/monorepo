# STA4. Station controller

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Read-only audit of `develop` at `db64ffd4`. Paths are relative to `projects/station/pulsar/satellite/`, except those starting with `docs/` or `README.md`, which are relative to `projects/station/pulsar/`.

## STA4-01. An incoming call does not end the running dialog, and the call can lose its microphone

- P2, bug, size M
- Where: `crates/pulsar/src/controller/call.rs:15`, `crates/pulsar/src/controller/voice.rs:333`, `crates/pulsar/src/controller/voice.rs:592`, `crates/pulsar/src/controller/voice.rs:200`, `crates/pulsar/src/controller/voice.rs:224`, `crates/pulsar/src/controller/voice.rs:243`, `crates/pulsar/src/controller/timers.rs:161`, `crates/pulsar/src/controller/entities.rs:653`
- Problem: `Incoming` turns streaming on but leaves the current dialog, wake claim and ring alone. When that dialog later ends, `finish_interaction` or `close_listening` calls `set_streaming(is_claiming())`, which is false, so the frontend stops sending audio and the other side hears nothing until the call ends. This happens when a call arrives while the speaker is talking (the call sound replaces the TTS, which ends the dialog) or listening (the 15 s limit or an HA error closes it). A late HA answer can also play over the call, and a ringing alarm keeps restarting during it while the action button hangs up the call instead of stopping the alarm.
- Fix: end the dialog and the claim, and settle the ring, on `Incoming`. Compute streaming in one function from call, listening and claim state. Add tests for a call during listening, speaking, a claim and a ring. M.

## STA4-02. Music can stay at 15 % volume after a call

- P2, bug, size S
- Where: `crates/pulsar/src/controller/call.rs:42`, `crates/pulsar/src/controller/media.rs:101`, `crates/pulsar/src/controller/mod.rs:695`
- Problem: During a call the phase is `Call`, so any `update_duck` (an announcement, a timer, the end of the dialog from STA4-01) turns ducking on. The `Ended` handler resumes the music but does not recompute ducking, so the music plays at the ducked gain until the next voice event.
- Fix: call `update_duck()` in the `Ended` branch after `call_active` is cleared, and add a test. S.

## STA4-03. After a call, Bluetooth music does not resume and Music Assistant is told to play instead

- P2, bug, size S
- Where: `crates/pulsar/src/controller/voice.rs:789`, `crates/pulsar/src/controller/voice.rs:810`, `crates/pulsar/src/controller/call.rs:42`
- Problem: `music_pause` pauses a playing phone over AVRCP and reports success, so the call remembers that it paused music. `music_resume` handles only the local player and Sendspin. The phone stays paused, and if Music Assistant is connected it gets a `play` command and may start an old queue.
- Fix: store which source was paused and resume that one. S.

## STA4-04. With "Nearest station answers" on, a second wake word during listening loses the start of the command

- P2, bug, size S
- Where: `crates/pulsar/src/controller/mod.rs:654`, `crates/pulsar/src/controller/voice.rs:213`
- Problem: While the 250 ms arbitration claim is open, audio must be collected for the new request. If the session is already listening, the audio branch sends it to the old HA run and never to the claim. When the claim is won, the new run starts without the words spoken in that window. The README promises that they are kept, and `docs/PENDING.md` says the setting is on at home.
- Fix: when a claim is open, push audio to it even while listening, and test that case. S.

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
- Problem: `set_streaming` is called by hand from many places, so an end of a call or a dialog can switch it off for the other one (see STA4-01). `drop_claim` leaves it to the caller to recompute ducking. `update_commands` also starts and stops the 10 minute resume window. Every end of a Sendspin stream counts as a pause. `music_resume` ignores a refusal, and «назад» shows its animation even when Home Assistant is not connected. `want_duck` and `want_volume_click` take rows of booleans, and button event names are plain strings in three files. All stage timings of a dialog are dropped when `IntentEnd` does not arrive.
- Evidence: reported by the workers who changed this code for #626 and #627; found by reading, `plausible`
- Fix: Compute streaming, ducking and commands from state in one place at the end of event handling; use a struct for duck reasons and an enum for button events; return the result of a resume and hand a refusal to Home Assistant as for «назад». M
