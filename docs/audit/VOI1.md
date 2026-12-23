# VOI1. Voice path in Home Assistant

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Path shorthand: `HV` = `projects/home-assistant/ha-voice`, `VP` = `solutions/voice-proxy/crates/voice-proxy/src`,
`CS` = `solutions/ha-config-sync/crates/ha-config-sync/src`. Home Assistant (HA) source was read at tag 2026.10.4;
`docs/STATE.md` names 2026.11.0 as the running version.

## VOI1-01. «Включи лампу» and «включи светильник» switch the LED strip instead

- P1, bug, size S
- Where: `HV/intent_scripts.yaml:52-69`, `HV/intent_scripts.yaml:80-97`, `HV/custom_sentences/ru/station_control.yaml` (`lists.light_target`)
- Problem: The sentence list returns an entity id in `light_target` (`out: "light.yeelink_..."`). The intent script looks for Russian word stems (`ламп`, `светильник`) in that value, finds none and falls to the `else` branch, `light.spalnia_lenta`. Every bedside lamp and monitor light phrase, on or off, acts on the strip. The speech is always «Включаю свет» / «Выключаю свет», because `target_entity` is an action variable that the speech template cannot see.
- Fix: Use `light_target` as `entity_id` when it starts with `light.`, map the label from `light_target` in the speech, and add a test that renders the target for each list value. S

## VOI1-02. ha-config-sync reports success after an interrupted or half-failed delivery, and HA keeps running the old config

- P2, design, size M
- Where: `CS/sync.rs:237-242`, `CS/sync.rs:279-289`, `CS/sync.rs:542-562`, `CS/sync.rs:124`, `CS/app.rs:67-83`
- Problem: Progress is judged only by file hashes and an in-memory flag. If files reach the disk but the check, reload or restart does not happen, the next cycle finds no drift, resets the backoff and records a successful check. This happens when the apply answer is lost, when the pod dies between apply and reload, when `restore` fails during rollback, and when the pod is replaced while a restart is deferred. The new files then stay unloaded, possibly without having passed `check_config`, until HA restarts for another reason. SIGTERM makes it more likely: the cycle is awaited inside the `select!` arm, so the signal is not handled until the pod is killed.
- Fix: Keep an "applied but not activated" marker with the desired digest next to the backups on the agent side, clear it only after `verify_hashes`, and run the check, reload and restart steps while it exists. Create the shutdown future once and check it between steps. M

## VOI1-03. After an HA restart during a ring the alarm state is stuck and «стоп» cannot clear it

- P2, bug, size S
- Where: `HV/input_text.yaml` (`scheduler_active_*`, `initial: ""`), `HV/input_boolean.yaml` (`alarm_ringing`), `HV/scripts.yaml:567-597`, `HV/scripts.yaml:2056-2106`, `HV/scripts.yaml:2742-2811`
- Problem: `alarm_ringing` is restored as `on`, but the active schedule and event ids come back empty and `alarm_loop` is not running. «Стоп» finds the alarm by its active window and stops it in the scheduler. Then `alarm_stop`, called by ha-bridge with ids, exits with `unknown_active_identity`, and the local check returns `other`, so the speaker says that another ring is active. The flag stays on. While it is on, `speak_text` is silent, the satellite watchdog is off, and config-sync restarts and the deploy preflight are blocked.
- Fix: Remove `initial` from the four `scheduler_active_*` helpers so they are restored together with the flag, and add a `homeassistant: start` automation that resumes or clears the ring. S

## VOI1-04. A station reconnect during a ring can stop the alarm

- P2, bug, size S
- Where: `HV/automations.yaml` (`alarm_button_stop`, compare `station_voice_previous`)
- Problem: The automation fires on any state change of the button event entity and checks only `event_type == 'action'`. When the station reconnects, the entity goes from `unavailable` back to its last event. If that was an `action` click, an alarm that is ringing is stopped without anyone touching the speaker.
- Fix: Add the same `from_state` conditions as in `station_voice_previous`, and a test for both automations. S

## VOI1-05. A second alarm during a ring overwrites the volume to restore

- P2, bug, size S
- Where: `HV/scripts.yaml:376-406`
- Problem: `alarm_start` saves the source and the "music was playing" flag only when no source is saved yet, but saves `alarm_previous_volume` every time. If a 7:00 alarm still rings when the 7:05 one fires, the saved volume is the alarm or ramp volume. After «стоп» the speaker stays at that volume.
- Fix: Move the volume save inside the existing guard, and base the guard on `alarm_ringing` as it was before the call. S

## VOI1-06. The satellite watchdog cuts off speech longer than 25 seconds

- P2, workaround, size S
- Where: `HV/automations.yaml` (`assist_satellite_responding_watchdog`), `HV/scripts.yaml:2143-2199`
- Problem: The watchdog reloads the ESPHome config entry after 25 s in `responding`. HA holds the satellite in `responding` for the whole announcement, and `speak_text` accepts up to 500 characters, about 35 s of Russian speech. A long but healthy announcement ends with the integration reloaded in the middle.
- Fix: Raise the threshold above the longest allowed speech, or trigger only when the station media player is not announcing. S

## VOI1-07. A late answer that ends with a question is spoken twice

- P2, bug, size S
- Where: `VP/services/ha.rs:182-217`, `VP/config.rs:19`
- Problem: A question goes through `assist_satellite.start_conversation`, which returns only after the speech has finished. The HA timeout is 3 s and the chart does not change it. Synthesis plus speech usually takes longer, so the call counts as failed and the same text is sent again through `script.schedule_announce`, over the first playback or the open microphone.
- Fix: Give this call its own timeout (60 s or more), and use the script only after a definite failure, not after a timeout. S

## VOI1-08. The announcement lease is shorter than the time the handler may take

- P2, bug, size S
- Where: `VP/services/queue.rs:17-20`, `VP/services/queue.rs:257-304`, `solutions/scheduler/crates/scheduler/src/store/event.rs:364`
- Problem: An event is leased for 120 s, but after speaking the handler waits up to 180 s for the station to become idle before it acknowledges. If the station stays busy or unavailable for more than two minutes, the scheduler rejects the acknowledgement and delivers the event again, up to five attempts. The `idle_timeout` outcome can never be recorded.
- Fix: Acknowledge right after the announcement and wait for idle before the next lease, or make the idle timeout clearly shorter than the lease. S

## VOI1-09. The sanitiser deletes a number at the start of a sentence

- P2, bug, size S
- Where: `VP/domain/sanitize.rs:63-67`
- Problem: Any line that starts with digits and a period is treated as a list item. The answer «1945. Война закончилась в мае.» is spoken without the year, and «7. Столько будет...» without the result. Separately, all `*` characters are removed, so "2*3=6" becomes "23=6".
- Fix: Strip a numeric prefix only when the text has at least two consecutive numbered lines, and strip `*`/`_` only as paired marks at word boundaries. S

## VOI1-10. «Выключи комп» never offers to cancel, and «включи комп» does not stop a pending shutdown

- P2, bug, size S
- Where: `HV/intent_scripts.yaml:520-572`, `HV/scripts.yaml:98-120`, `HV/templates.yaml:26-42`, `HV/README.md` (Komp section)
- Problem: HA runs the action before it renders the speech. `KompOff` has just written `komp_off_requested`, so the answer is always «Комп уже выключается.» and the cancel hint is never spoken. `KompOn` within the 60 s delay only sends Wake-on-LAN to a PC that is still running; the scheduled shutdown goes ahead and the PC stays off, although the speech says it is being switched on. The README says that "turn off" then "turn on" turns the PC back on.
- Fix: Return the result from the action and use `action_response` in the speech. In `switch.komp.turn_on`, call `script.komp_cancel_shutdown` when a shutdown was requested less than 60 s ago. S

## VOI1-11. The voice profile and music route are reset by every HA restart

- P2, bug, size S
- Where: `HV/input_select.yaml`, `HV/input_number.yaml`, `HV/README.md` (Routing), `HV/schedules_dashboard.yaml` («Голос» view)
- Problem: `initial: «Личный»` makes HA skip state restore. After a restart in the work profile, free speech goes to the personal instance until someone notices. The README and the dashboard both say the value is restored. `music_route` and `alarm_volume` are reset for the same reason, so an alarm volume changed in HA does not survive a restart.
- Fix: Remove `initial` from `ricardo_voice_profile`, `music_route` and `alarm_volume`. The first start already takes the first option for selects; set the alarm volume once by hand. S

## VOI1-12. «Удали заметку» deletes every match and reports success even when nothing matched

- P2, bug, size S
- Where: `HV/scripts.yaml:3333-3361`, `HV/intent_scripts.yaml` (`StationNoteDelete`)
- Problem: The script removes all notes that contain the phrase, including completed ones it finds, with no confirmation or count. «Удали заметку про молоко» with three such notes deletes three. The answer is a fixed «Заметка удалена.», also when no note matched.
- Fix: Return `ok`, `not_found` or `ambiguous` as `schedule_reminder_delete` does, delete only a single match, and speak the result. S

## VOI1-13. About 1,080 lines of schedule scripts have no caller

- P2, dead-code, size M
- Where: `HV/scripts.yaml:427`, `:1920`, `:1966`, `:2201-2740`, `:2866-3287`, `HV/README.md` ("remain for Android and sound")
- Problem: Time phrases now go to the assistant and the mcp-gateway tools, but 18 scripts for creating, listing, changing and deleting alarms, timers and reminders remain, plus `alarm_announce`. They are a second implementation of the scheduler client that has to be tested, and they have their own faults: moving a one-shot alarm resets its date to today or tomorrow, and an auto label such as «Будильник 07:00» stays after a move to 08:00. The README says Android needs them, but the Android project does not mention any of them.
- Fix: Delete the scripts, their tests, the deny-list patterns and the README sentence. Keep `scheduler_rpc`, `scheduler_list`, `scheduler_active_alarm`, `scheduler_confirm_ring_stopped`, and the stop and snooze scripts. M

## VOI1-14. An alarm or timer question from the assistant does not reopen the microphone

- P2, design, size M
- Where: `HV/intent_scripts.yaml` (`StationTimeRoute*`)
- Problem: These intents call `conversation.process` and speak only the reply text. The `continue_conversation` flag is not passed on, so for «поставь будильник» the assistant can ask «На какое время?» and the speaker stops listening. No conversation id is passed either.
- Evidence: plausible. The HA default agent source has no `continue_conversation` handling, so a local intent cannot set it. A live turn would show whether the station keeps listening for another reason.
- Fix: When the reply asks to continue, start the follow-up with `assist_satellite.start_conversation`, or send these phrases to the assistant outside the local intent path. M

## VOI1-15. A pending late answer is lost when voice-proxy restarts or gets one bad reply

- P3, design, size M
- Where: `VP/services/results.rs:68-137`, `VP/services/gateway.rs:106-115`
- Problem: An answer can be awaited for up to 15 minutes, only in process memory. A deploy cancels the polling and nobody hears the result. One undecodable `result` body has the same effect: it becomes an empty status, which ends the polling instead of being retried like other gateway errors.
- Fix: Return `GatewayError::Decode` from `result`. Store pending `(thread_id, after_seq, profile)` as a scheduler task and resume it on start. M

## VOI1-16. If the enqueue answer is lost, the late answer is spoken twice

- P3, bug, size S
- Where: `VP/services/results.rs:139-167`, `VP/services/queue.rs:133`
- Problem: Any enqueue error, including a timeout after the scheduler stored the task, leads to a direct announcement. The queued copy is spoken later as well. The direct path also skips the profile and idle checks, so it can talk over a dialogue.
- Fix: Retry the enqueue with the same idempotency key, and announce directly only when the connection was refused. S

## VOI1-17. The deploy smoke phrase can reach the owner's active bb thread

- P3, bug, size S
- Where: `VP/api.rs:192-217`, `solutions/mcp-gateway/crates/mcp-gateway/src/voice.rs:335-353`
- Problem: The probe flag only adds an upstream header. Before that, the phrase is routed like any other. With agent mode on in the personal profile, a deploy sends the smoke text to the active thread and the speaker later announces the reply. The README promises that the smoke does not reach the owner's voice history.
- Fix: Skip `router.route()` for a probe and use the default target; add a test with a router. S

## VOI1-18. «Забей» and «проехали» do not cancel a follow-up

- P3, bug, size S
- Where: `VP/domain/cancel.rs:5-15`, `HV/custom_sentences/ru/station_control.yaml` (`StationCancel`)
- Problem: HA knows 11 cancel phrases and voice-proxy 9. In a follow-up HA bypasses local intents, so these two go to the assistant as a normal request.
- Fix: Add both phrases, and a test that compares the proxy list with the YAML. S

## VOI1-19. A failing deferred restart is repeated without backoff

- P3, bug, size S
- Where: `CS/sync.rs:243-268`
- Problem: The deferred branch neither checks nor records the retry backoff, and `restart_pending` stays set after a failure. If HA needs more than five minutes to boot, each following cycle that finds it up restarts it again.
- Fix: Use the same backoff in this branch, and stop repeating a restart after HA has gone down and come back. S

## VOI1-20. The HAOS agent leaves staging directories and can name the wrong file

- P3, bug, size S
- Where: `solutions/ha-config-sync/agent/ha-config-agent.sh:112-206`
- Problem: Every `fail` in `apply_files` exits without removing `staging/apply.*`, and prune handles only backups. When a move fails, `restore_backup` reuses the variables `work` and `path`, so the message "move failed for ..." does not name the file that failed.
- Fix: Remove the work directory in an EXIT trap together with the lock, and save the path before the restore. S

## VOI1-21. Volume by percent is rounded to tens and never goes below 10%

- P3, bug, size S
- Where: `HV/intent_scripts.yaml:164-189`, `HV/scripts.yaml:20-55`
- Problem: «Громкость 25%» sets 20%, "33%" sets 30%, and "5%" or "0%" sets 10% while the speaker says «Громкость 0». On the Spotify route a second volume command is dropped while the first is still waiting for the Spotify API, because the script is `mode: single`.
- Fix: Use `percent` directly when present, and make `spotify_connect_set_volume` `mode: restart`. S

## VOI1-22. Music scripts report success without checking it, and «третий» never works

- P3, bug, size S
- Where: `HV/scripts.yaml:275-295`, `HV/scripts.yaml:1138-1156`, `HV/scripts.yaml:1239`, `HV/scripts.yaml:16`, `HV/custom_sentences/ru/station_music.yaml` (`index`)
- Problem: On the Music Assistant route `play_media` runs with `continue_on_error` and the script always returns `ok`, so the speaker says it is playing when it is not. Only two candidates are saved, but the sentences accept «третий», which always answers «Такого варианта нет.». Liked Songs accepts only HTTP 204, while the queue script also accepts 200 and 202.
- Fix: Check the player state after a short wait before returning `ok`, remove «третий» or save three candidates, and use one list of success codes. S

## VOI1-23. The live end-to-end checks can no longer pass

- P3, tests, size S
- Where: `projects/home-assistant/e2e/kubernetes_runtime.py:26-33`, `:52-60`, `projects/home-assistant/e2e/live_scheduler_voice.py:104-190`
- Problem: The endpoint check expects 7 results and then a set of exactly 6 names, one per result, which cannot both be true. The workload check expects 5 Deployments in `home-assistant`, where the scheduler, bridge, gateway and others now run too. The scheduler voice test expects speech from the removed local time intents («установлен»), while the phrases now go to the assistant.
- Fix: Compare with the exporter's 6 names, check workloads by name, and rewrite or delete the scheduler voice test. S

## VOI1-24. Two workers poll HA and the scheduler every second, day and night

- P3, performance, size S
- Where: `VP/app.rs:102-131`, `VP/services/queue.rs:211-223`
- Problem: Each profile has its own worker and reads the profile separately. While idle this is about four HA requests and one scheduler lease per second, for a queue that is almost always empty.
- Fix: Use one worker that reads the profile once and leases that queue, and check the station only when an event exists or poll every few seconds. S

## VOI1-25. Dead code and leftovers

- P3, dead-code, size S
- Where: `VP/relay/sse.rs:57`, `VP/openai.rs:134-160`, `VP/domain/announce.rs:3`, `VP/api.rs:95-108`, `CS/sync.rs:589-610`, `CS/agent.rs:134`, `CS/app.rs:124-126`, `packages/rust/voice-contract/src/lib.rs:5-8`, `projects/home-assistant/deploy/health-exporter/crates/health-exporter/src/lib.rs:101-140`, `projects/home-assistant/scripts/verify.sh`
- Problem: These items have no production user: `is_exhausted`, `ChatResponse`/`ResponseChoice`, a duplicate `SPEECH_AGENTS_DOWN`, `upstream_base`, the `cancel_count` getter, `describe_agent_error`, `describe_ha_error`, `expected_version`, `DEFAULT_INTERVAL`, `SyncMode`, and the deprecated `ricardo_endpoint_*` metrics. `mcp-gateway` keeps its own copies of the voice-contract constants. `verify.sh` inspects Docker containers from before the K3s move.
- Evidence: confirmed by name search. The Rust names were searched in the scope crates, the metrics and the script in the whole repository. The network files in `configs/` and the driver patch also look unused, but may be host reference copies (plausible).
- Fix: Delete them, and import the contract constants in `mcp-gateway`. S

## VOI1-26. voice-proxy has this home's entity names as defaults

- P3, design, size S
- Where: `VP/config.rs:17-28`
- Problem: The reusable solution defaults to this speaker's satellite, media player and profile helper. `AGENTS.md` says solutions must not depend on a project, and the chart does not set these values, so a rename in HA breaks routing with no visible setting to change.
- Fix: Make the entity ids required when routing is on, and set them in the chart. S

## VOI1-27. Documentation that no longer matches the code

- P3, docs, size S
- Where: `HV/README.md` (HA configuration), `solutions/voice-proxy/README.md:48`, `projects/home-assistant/observability/README.md`
- Problem: The secrets list says every key is required but omits `station_base_url`, `spotify_token_payload`, `spotify_play_url` and `spotify_liked_payload`, so an HA rebuilt from it does not load its config. The same section says `input_text` does not restore state; it does, unless `initial` is set. The voice-proxy README says 180 s per upstream request, but it is a read timeout that restarts with every chunk, so a slow stream has no total limit. The observability README omits the `openbao` namespace from the collected logs.
- Fix: Correct the four statements, and add a test that compares `!secret` names with the README list. S
