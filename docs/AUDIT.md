# Project audit

Open findings of the audit of the whole repository on 2026-12-23: 385 in
total, 6 P1, 151 P2, 228 P3. This file is the list and the order; the
place, the problem and the fix of each finding are in `audit/<module>.md`.
Accepted work that is not a finding stays in [`PENDING.md`](PENDING.md).

- P1: data loss, an outage, or a function in use that does not work. P2: a wrong
  result in a rarer case, or a design that keeps producing bugs. P3: the rest.
- Size: S under an hour, M under a day, L more.
- The findings come from reading the code; a few were reproduced. All P1 and a
  sample of P2 were checked a second time. Items whose cause is not proven carry
  an Evidence line. Confirm a finding against the current code before fixing it.
- Security findings are not listed here.
- Close a finding in the PR that fixes it: delete its line here and its section
  in `audit/`. Delete a module file when it is empty. If a finding turns out to
  be wrong, delete it the same way and say why in the PR.

## Modules

| File | Module | P1 | P2 | P3 |
|---|---|---:|---:|---:|
| [AND1](audit/AND1.md) | Android core | 0 | 6 | 12 |
| [STA1](audit/STA1.md) | Station audio and media | 0 | 4 | 6 |
| [SRV1](audit/SRV1.md) | agent-host: watch, tracks, Telegram | 1 | 10 | 9 |
| [SRV2](audit/SRV2.md) | Scheduler and executors | 0 | 10 | 14 |
| [VOI1](audit/VOI1.md) | Voice path in Home Assistant | 1 | 13 | 13 |
| [INF1](audit/INF1.md) | Kubernetes and home infrastructure | 1 | 10 | 9 |
| [CI1](audit/CI1.md) | CI, build and platform | 0 | 11 | 14 |
| [AND2](audit/AND2.md) | Android: chat, assistant, scenarios | 1 | 11 | 7 |
| [AND3](audit/AND3.md) | Android: alarms, control | 1 | 6 | 13 |
| [AND4](audit/AND4.md) | Android: VPN, secrets, settings | 0 | 10 | 12 |
| [AND5](audit/AND5.md) | Android: app, music, calls, push | 0 | 9 | 13 |
| [STA2](audit/STA2.md) | Station protocols and radio | 0 | 1 | 11 |
| [STA3](audit/STA3.md) | Station UI, updates, deploy, tools | 0 | 6 | 13 |
| [SRV3](audit/SRV3.md) | agent-host: core | 0 | 8 | 6 |
| [SRV4](audit/SRV4.md) | mcp-gateway and shared chat | 0 | 8 | 13 |
| [SRV5](audit/SRV5.md) | Secrets, access, Windows logon, push | 1 | 2 | 15 |
| [APP1](audit/APP1.md) | Bulb | 0 | 7 | 15 |
| [APP2](audit/APP2.md) | code-index, bb plugins, currency bot | 0 | 11 | 13 |
| [STA4](audit/STA4.md) | Station controller | 0 | 4 | 9 |
| [DOC1](audit/DOC1.md) | Documentation and shared packages | 0 | 4 | 11 |

## Order

1. Messages to other people and the border between assistants: SRV1-01, SRV1-02,
   AND2-02.
2. Alarms: AND3-01, SRV2-09, SRV2-01, VOI1-03, VOI1-04, VOI1-05, AND3-02,
   AND3-05, AND3-06.
3. Small fixes of broken functions: VOI1-01, AND2-01, SRV5-01, INF1-01.
4. Backups and alerts that look healthy when they are not: SRV2-05, SRV2-06,
   CI1-01, CI1-02, INF1-02, INF1-03, SRV4-01, SRV1-03, SRV1-04.
5. Repeated or old commands and answers: SRV2-02, SRV3-01, SRV3-02, APP2-01,
   APP2-02, VOI1-07, AND1-03.
6. Calls on the station: STA4-01 to STA4-03, STA1-01 to STA1-04, AND5-01.
7. VPN on the phone, before its acceptance: AND4-01 to AND4-07.
8. Releases and rollback: CI1-04 to CI1-06, CI1-11, STA3-01, DOC1-01, DOC1-02,
   INF1-04.
9. The other P2, then P3 together with the next change of the same module.

## P1

### agent-host: watch, tracks, Telegram (SRV1, P1)

- [ ] SRV1-01 (bug, M): Pressing Send on several cards posts the wrong draft and marks an unsent one as sent

### Voice path in Home Assistant (VOI1, P1)

- [ ] VOI1-01 (bug, S): «Включи лампу» and «включи светильник» switch the LED strip instead

### Kubernetes and home infrastructure (INF1, P1)

- [ ] INF1-01 (bug, S): Traefik refuses the Nexus middleware, so both Nexus routes cannot be built

### Android: chat, assistant, scenarios (AND2, P1)

- [ ] AND2-01 (bug, S): Photos in the conversation are decoded to about 2 pixels wide

### Android: alarms, control (AND3, P1)

- [ ] AND3-01 (bug, S): A snoozed alarm is shown as ringing, and tapping it on Home cancels it

### Secrets, access, Windows logon, push (SRV5, P1)

- [ ] SRV5-01 (bug, S): Eight abandoned step-up challenges block reveal, update, rollback and delete until the pod restarts


## P2

### Android core (AND1, P2)

- [ ] AND1-01 (bug, S): A cancelled stream keeps its socket until the server sends something
- [ ] AND1-02 (bug, S): If the first `/v1/me` fails, the owner's sections stay hidden
- [ ] AND1-03 (bug, S): Commands can be sent twice when a pooled connection dies
- [ ] AND1-04 (bug, S): A change signalled during a running fetch is lost
- [ ] AND1-05 (bug, M): Time and date pickers lose their result after rotation
- [ ] AND1-06 (bug, S): Secret paths with `@` or `+` go to the wrong URL

### Station audio and media (STA1, P2)

- [ ] STA1-01 (bug, S): One lost call packet plays 120 ms of audio instead of 20 ms
- [ ] STA1-02 (bug, S): The call signalling reconnect delay never returns to 1 s
- [ ] STA1-03 (bug, S): Call RPCs have no timeout and block the media loop and the hangup
- [ ] STA1-04 (bug, S): A media disconnect noticed while sending microphone audio is lost

### agent-host: watch, tracks, Telegram (SRV1, P2)

- [ ] SRV1-02 (bug, M): Owner actions made during a watch run are overwritten when the run ends
- [ ] SRV1-03 (bug, S): After one failure the alert relay stops using the Telegram channel until restart
- [ ] SRV1-04 (bug, M): Alerts and alert updates that Telegram refuses are never retried
- [ ] SRV1-05 (bug, S): Telegram `/sync` blocks the whole bot while sources refresh
- [ ] SRV1-06 (bug, S): Rate-limited Telegram calls are dropped, so answers stay cut
- [ ] SRV1-07 (bug, S): A worker interrupted while starting blocks its track forever
- [ ] SRV1-08 (bug, S): Buttons on «Готово», stale and «Обновление» cards do nothing
- [ ] SRV1-09 (bug, M): Telegram suggestion buttons and confirmations go to the active chat
- [ ] SRV1-10 (bug, S): If the watch state cannot be saved, the watch runs in a loop
- [ ] SRV1-11 (bug, S): The same source problem notifies the owner on every run

### Scheduler and executors (SRV2, P2)

- [ ] SRV2-01 (bug, M): A one-second Home Assistant failure delays an alarm, timer or phone command by the whole lease
- [ ] SRV2-02 (bug, M): ha-control can replay an old command after a newer one
- [ ] SRV2-03 (bug, S): Time-triggered scenarios are closed after 15 minutes, so their retry never happens and long runs are recorded as skipped
- [ ] SRV2-04 (bug, M): A stale or partial catalog turns a temporary HA outage into a permanent failure
- [ ] SRV2-05 (bug, S): The scheduler backup is written to a different directory from the one checks and restore use
- [ ] SRV2-06 (bug, M): backup.sh scales the scheduler down without suspending Flux, and skips the scenario ledger
- [ ] SRV2-07 (bug, S): A scenario whose one-shot trigger has fired cannot be edited or enabled again
- [ ] SRV2-08 (bug, S): Cancelling a timer that has fired does not cancel its undelivered announcement
- [ ] SRV2-09 (bug, S): An alarm turned off during snooze still rings
- [ ] SRV2-10 (design, M): A dead worker task leaves the executor pod healthy, while a scheduler outage restarts healthy executors

### Voice path in Home Assistant (VOI1, P2)

- [ ] VOI1-02 (design, M): ha-config-sync reports success after an interrupted or half-failed delivery, and HA keeps running the old config
- [ ] VOI1-03 (bug, S): After an HA restart during a ring the alarm state is stuck and «стоп» cannot clear it
- [ ] VOI1-04 (bug, S): A station reconnect during a ring can stop the alarm
- [ ] VOI1-05 (bug, S): A second alarm during a ring overwrites the volume to restore
- [ ] VOI1-06 (workaround, S): The satellite watchdog cuts off speech longer than 25 seconds
- [ ] VOI1-07 (bug, S): A late answer that ends with a question is spoken twice
- [ ] VOI1-08 (bug, S): The announcement lease is shorter than the time the handler may take
- [ ] VOI1-09 (bug, S): The sanitiser deletes a number at the start of a sentence
- [ ] VOI1-10 (bug, S): «Выключи комп» never offers to cancel, and «включи комп» does not stop a pending shutdown
- [ ] VOI1-11 (bug, S): The voice profile and music route are reset by every HA restart
- [ ] VOI1-12 (bug, S): «Удали заметку» deletes every match and reports success even when nothing matched
- [ ] VOI1-13 (dead-code, M): About 1,080 lines of schedule scripts have no caller
- [ ] VOI1-14 (design, M): An alarm or timer question from the assistant does not reopen the microphone

### Kubernetes and home infrastructure (INF1, P2)

- [ ] INF1-02 (bug, M): Failed delivery of alerts to the app chat is not reported as such
- [ ] INF1-03 (bug, S): A missing backup of CT 103 never raises an alert
- [ ] INF1-04 (bug, M): The station updater marks a good release as failed when Home Assistant is away
- [ ] INF1-05 (bug, S): The updater's failed set is kept too long and can be cleared by a restart
- [ ] INF1-06 (bug, S): Vaultwarden sync reports an item as unchanged after its attachments were lost
- [ ] INF1-07 (bug, S): Vaultwarden sync removes the recovery keys from the bootstrap item
- [ ] INF1-08 (bug, M): Changes to assistant prompts do not reach the running assistant
- [ ] INF1-09 (bug, S): App and Telegram prompts contradict the persona on alarms and timers
- [ ] INF1-10 (design, M): Every merge to develop upgrades both agent-host releases and runs a model turn
- [ ] INF1-11 (bug, S): The offsite backup leaves staging data and a restic lock after a kill

### CI, build and platform (CI1, P2)

- [ ] CI1-01 (bug, S): The backup status and OpenBao snapshot commands use whatever cluster the default kubeconfig points to
- [ ] CI1-02 (bug, M): `backup:status` prints `[ok]` for a backup that stopped running
- [ ] CI1-04 (bug, S): A manual native rebuild takes the next release's version, or fails for Pulsar
- [ ] CI1-05 (bug, S): The "release every unit" fallbacks of `deploy-home` leave units out
- [ ] CI1-06 (bug, S): Changing the image definitions of five services selects no image build
- [ ] CI1-07 (bug, S): The no-comments check stops reading a file after a here-string or an indented YAML heredoc
- [ ] CI1-08 (bug, S): `mise run test repository` always fails on actionlint
- [ ] CI1-09 (tests, S): `mise run test` and `mise run check` skip 16 Python suites that CI runs
- [ ] CI1-10 (bug, S): `mise run deploy --watch` can watch the previous run and report success
- [ ] CI1-11 (design, M): One failing native unit blocks publishing of all the others
- [ ] CI1-12 (performance, M): The disk caches of all native builds are restored but never saved

### Android: chat, assistant, scenarios (AND2, P2)

- [ ] AND2-02 (design, M): Conversations, queued messages and push links are not bound to an assistant instance
- [ ] AND2-03 (bug, S): "Reload" after a scenario conflict loads the same stale scenario
- [ ] AND2-04 (bug, M): Editing a scenario step erases parameters the editor does not know
- [ ] AND2-05 (bug, S): A REST response moves the event cursor past updates the stream has not delivered
- [ ] AND2-06 (bug, S): The chat list misses changes that happen while its stream is reconnecting
- [ ] AND2-07 (bug, S): A message to a deleted session is retried forever
- [ ] AND2-08 (bug, S): Text typed for a card reply is lost when the action fails
- [ ] AND2-09 (bug, M): The app sends several attachments but shows only the first of each kind
- [ ] AND2-10 (bug, S): Photo orientation is lost before upload
- [ ] AND2-11 (bug, S): Unreadable documents and broken audio files crash the app
- [ ] AND2-12 (performance, S): The session stream stays open while the app is in the background

### Android: alarms, control (AND3, P2)

- [ ] AND3-02 (bug, M): One-shot alarms and reminders keep today's date when the chosen time has already passed
- [ ] AND3-03 (bug, M): Home alarm and reminder rows compute "now" only when data changes
- [ ] AND3-04 (bug, S): A light adjustment counts as done as soon as the lamp is on
- [ ] AND3-05 (bug, M): A second action during a running request is dropped without a message
- [ ] AND3-06 (bug, M): Undo of a deleted alarm can lose the alarm
- [ ] AND3-07 (bug, S): An editor restored after process death does not follow its item

### Android: VPN, secrets, settings (AND4, P2)

- [ ] AND4-01 (bug, S): When Android stops the WireGuard service, the app keeps showing "Connected" and never reconnects
- [ ] AND4-02 (bug, M): The WireGuard private key is replaced before the server accepts it, so a failed reissue breaks the VPN permanently
- [ ] AND4-03 (bug, S): A disconnect while the tunnel is starting leaves the tunnel up and shows "Disconnected"
- [ ] AND4-04 (bug, M): Connecting without a ready profile blocks every request of the app for up to 20 s, including the request for that profile
- [ ] AND4-05 (bug, S): A new WireGuard key is tried for 10 s, but the server applies it only within 30 s
- [ ] AND4-06 (bug, S): The phone never refreshes a saved VPN profile, so server-side changes do not reach it
- [ ] AND4-07 (bug, S): The fallback state shows a "Disconnect" button that connects
- [ ] AND4-08 (bug, S): Biometric prompts crash on Android 9, and step-up also crashes on Android 10
- [ ] AND4-09 (bug, S): "Remove stored token" does nothing visible and does not remove the token
- [ ] AND4-10 (bug, S): The update dialog closed with Back returns on the next state change or app start from background

### Android: app, music, calls, push (AND5, P2)

- [ ] AND5-01 (bug, M): Hanging up and closing the call screen while the call is dialing still rings the station
- [ ] AND5-02 (bug, M): Tapping a Secrets notification on a cold start opens the app without opening the secret
- [ ] AND5-03 (bug, S): A new ordinary notification replaces the previous unread one
- [ ] AND5-04 (bug, M): A failed push registration is not retried
- [ ] AND5-05 (bug, S): Find-phone crashes the app when Android refuses the foreground service
- [ ] AND5-06 (bug, S): An old find-phone request rings when the phone comes back online
- [ ] AND5-07 (bug, S): Music state freezes when `/v1/player` takes longer than a second
- [ ] AND5-08 (bug, S): The audio route of one call leaks into the next
- [ ] AND5-09 (bug, M): Closing WebRTC media races with signalling on another thread

### Station protocols and radio (STA2, P2)

- [ ] STA2-01 (docs, M): The Pulsar docs send the reader to file headers and rustdoc that no longer exist, so two contracts are not written down

### Station UI, updates, deploy, tools (STA3, P2)

- [ ] STA3-01 (bug, S): Pulsar firmware cannot be republished: `--replace` is ignored, and a half-finished publish cannot be rerun
- [ ] STA3-02 (bug, M): BLE Wi-Fi recovery can advertise without a GATT service
- [ ] STA3-03 (design, M): Four mute presses and the HA Bluetooth intents drive two Bluetooth managers
- [ ] STA3-04 (bug, M): `station-root.sh --fortress` replaces the applied keeper with an older one
- [ ] STA3-05 (bug, S): Fortress checks report "off" for the files that are applied
- [ ] STA3-06 (bug, S): `deconz_read.py` crashes on every start

### agent-host: core (SRV3, P2)

- [ ] SRV3-01 (bug, S): The connector check lets the turn without connectors run to its end, then runs the same request again
- [ ] SRV3-02 (bug, S): cli-rpc: a cancelled turn can keep running, and its answer is returned for the next question
- [ ] SRV3-03 (bug, M): Config reload rejects every change when the workspace overlay uses a secret from `mcp_env_dir`
- [ ] SRV3-04 (bug, S): cli-rpc: an MCP server that is down for a moment stays closed for the life of the warm process
- [ ] SRV3-05 (bug, S): cli-rpc: if the idle warm process has died, the next message fails
- [ ] SRV3-06 (bug, M): One failure that looks like an auth error blocks Telegram until the credentials file changes
- [ ] SRV3-07 (bug, S): cli-stream records the tokens of the whole turn as the context size
- [ ] SRV3-08 (bug, M): `agent-host cli` does not get the MCP secrets and drops the channel policy silently

### mcp-gateway and shared chat (SRV4, P2)

- [ ] SRV4-01 (bug, S): Firing alerts never reach the phone as a push
- [ ] SRV4-02 (bug, M): The push relay ignores "do not notify" and pushes the same message again on every update
- [ ] SRV4-03 (bug, S): Deleting a chat makes the event cursor go backwards, so clients miss messages
- [ ] SRV4-04 (bug, S): Log search looks only at the last N lines, not at the requested period
- [ ] SRV4-05 (bug, M): Status and report timeouts are never applied, and the checks run one by one
- [ ] SRV4-06 (bug, S): Reminders longer than about 40 Russian letters are refused
- [ ] SRV4-07 (bug, S): Alert cards and their Telegram copies show UTC time
- [ ] SRV4-08 (bug, S): `infra_query` returns zeros for range queries and an unclear error for scalars

### Secrets, access, Windows logon, push (SRV5, P2)

- [ ] SRV5-02 (bug, M): A timeout or disconnect after the OpenBao write loses the audit line and the push
- [ ] SRV5-03 (bug, M): An abandoned unlock long-poll can consume the grant meant for the current provider

### Bulb (APP1, P2)

- [ ] APP1-01 (bug, M): After a self-update nothing restarts a crashing engine, so the automatic rollback does not start
- [ ] APP1-02 (bug, M): Scene motion becomes choppy and then stops after hours of uptime because phases and time are `f32`
- [ ] APP1-03 (bug, M): macOS system audio is started once and never recovers from a failure
- [ ] APP1-04 (bug, M): Track titles in scripts outside two font families are drawn as missing glyphs
- [ ] APP1-05 (design, M): GLSL for Android and the web wallpaper is copied by hand, the spill shader has no generator, and CI checks neither
- [ ] APP1-06 (bug, S): Weather location is looked up once at start and never retried
- [ ] APP1-07 (bug, S): An invalid shader in a hot-reloaded package can crash the engine instead of keeping the old version

### code-index, bb plugins, currency bot (APP2, P2)

- [ ] APP2-01 (bug, S): `send` can return an old answer as the answer to a new message
- [ ] APP2-02 (bug, M): A failure after delivery makes a retry with the same key send the message twice
- [ ] APP2-03 (bug, M): `compact` leaves no state, so the documented queueing, reminder and cooldown do not work after it
- [ ] APP2-04 (bug, S): The HOUR alert often compares with a rate from two hours ago
- [ ] APP2-05 (bug, S): One Telegram message gives the same rate opposite labels
- [ ] APP2-06 (design, S): Nobody is told when the currency bot stops getting rates
- [ ] APP2-07 (bug, S): `bb profiles providers` accepts a broken list and can block the profile
- [ ] APP2-08 (bug, S): A wrong `defaultProfile` silently removes isolation and limits
- [ ] APP2-09 (bug, M): "Add project" can create the project on the wrong machine
- [ ] APP2-10 (bug, S): `status` says nothing is running when the profiles plugin is down
- [ ] APP2-11 (tests, M): Most of `bb-profiles` is never type-checked, built or tested in CI

### Station controller (STA4, P2)

- [ ] STA4-01 (bug, M): An incoming call does not end the running dialog, and the call can lose its microphone
- [ ] STA4-02 (bug, S): Music can stay at 15 % volume after a call
- [ ] STA4-03 (bug, S): After a call, Bluetooth music does not resume and Music Assistant is told to play instead
- [ ] STA4-04 (bug, S): With "Nearest station answers" on, a second wake word during listening loses the start of the command

### Documentation and shared packages (DOC1, P2)

- [ ] DOC1-01 (docs, M): The documented app rollback is undone by image automation within about 10 minutes
- [ ] DOC1-02 (docs, S): The emergency freeze commands do not exist: `kubectl suspend` and `kubectl resume`
- [ ] DOC1-03 (bug, M): `home-config` prefers the direct variable, while its documentation promises that the file wins
- [ ] DOC1-04 (docs, S): The wake word guide builds Pulsar with the version `v0.6`, which the updater treats as unknown


## P3

### Android core (AND1, P3)

- [ ] AND1-07 (bug, S): A reload keeps entries that the server no longer has
- [ ] AND1-08 (performance, S): Scrolling a one-page list loads the first page again
- [ ] AND1-09 (bug, S): `PagedList.dispatch` can overwrite a page that has just loaded
- [ ] AND1-10 (bug, S): The intercom stream checks the wrong end-of-stream flag
- [ ] AND1-11 (bug, S): Reconnect delay never resets after a healthy connection
- [ ] AND1-12 (bug, S): Saving a token or a theme can wait forever
- [ ] AND1-13 (workaround, S): The device id is read with `runBlocking` and a failure is kept for the whole process
- [ ] AND1-14 (bug, S): Some read requests do not get the connection retry
- [ ] AND1-15 (performance, S): Remote Config is read on the main thread at start
- [ ] AND1-16 (dead-code, M): Unused code in core
- [ ] AND1-17 (tests, S): detekt skips the tests of eight modules
- [ ] AND1-19 (docs, S): README statements that contradict the code

### Station audio and media (STA1, P3)

- [ ] STA1-05 (bug, S): If answering fails, the server is not told and the phone keeps ringing
- [ ] STA1-06 (design, M): One detector error turns off the custom wake word until restart
- [ ] STA1-07 (bug, S): Call underruns are missing from the metric, and two playback log values are wrong
- [ ] STA1-08 (tests, M): Several tests cannot fail when the code breaks
- [ ] STA1-09 (dead-code, S): Unused code, including a speaker "unmute" that would mute
- [ ] STA1-10 (docs, S): Pulsar docs contradict the code in several places

### agent-host: watch, tracks, Telegram (SRV1, P3)

- [ ] SRV1-12 (workaround, M): The result of a send is guessed from the model's text
- [ ] SRV1-13 (bug, S): Telegram can offer Send for a draft that is only partly shown
- [ ] SRV1-14 (bug, S): A track with two pull requests closes when the first one merges
- [ ] SRV1-15 (bug, S): Worker reports can reopen a closed track or leave it "running"
- [ ] SRV1-16 (bug, S): Items after the fiftieth are lost silently
- [ ] SRV1-17 (bug, S): Long Telegram answers can be split in the middle of a word
- [ ] SRV1-18 (bug, S): No typing indicator while a tool runs
- [ ] SRV1-19 (dead-code, S): Two constants have no production use
- [ ] SRV1-20 (docs, S): The command lists in the README and `/help` are incomplete

### Scheduler and executors (SRV2, P3)

- [ ] SRV2-11 (bug, S): ha-bridge and ha-control never log failed leases or acks
- [ ] SRV2-12 (bug, M): Recurring times are converted with a fixed January offset
- [ ] SRV2-13 (bug, S): Executor attempt limits are above the scheduler's and never apply
- [ ] SRV2-14 (design, S): The ha-bridge solution contains this home's entity ids and time zone
- [ ] SRV2-15 (workaround, S): ha-control requires the legacy app token only for its own healthcheck command
- [ ] SRV2-16 (dead-code, S): The skip-occurrence code and test cover a state that cannot occur
- [ ] SRV2-17 (dead-code, S): Unused functions, types and dependencies
- [ ] SRV2-18 (design, M): ha-bridge binaries and the scheduler repeat the same code
- [ ] SRV2-19 (design, M): Localised errors are chosen by matching English sentences
- [ ] SRV2-20 (performance, M): HA discovery and scenario listing do more work than needed
- [ ] SRV2-21 (design, S): Deleted schedules, finished timers and revoked tokens are never purged
- [ ] SRV2-22 (bug, M): A dropped intercom connection can keep an endpoint online and a call busy
- [ ] SRV2-23 (docs, S): READMEs and script help describe things that do not exist
- [ ] SRV2-24 (tests, S): CI does not check that generated protobuf code matches the proto files

### Voice path in Home Assistant (VOI1, P3)

- [ ] VOI1-15 (design, M): A pending late answer is lost when voice-proxy restarts or gets one bad reply
- [ ] VOI1-16 (bug, S): If the enqueue answer is lost, the late answer is spoken twice
- [ ] VOI1-17 (bug, S): The deploy smoke phrase can reach the owner's active bb thread
- [ ] VOI1-18 (bug, S): «Забей» and «проехали» do not cancel a follow-up
- [ ] VOI1-19 (bug, S): A failing deferred restart is repeated without backoff
- [ ] VOI1-20 (bug, S): The HAOS agent leaves staging directories and can name the wrong file
- [ ] VOI1-21 (bug, S): Volume by percent is rounded to tens and never goes below 10%
- [ ] VOI1-22 (bug, S): Music scripts report success without checking it, and «третий» never works
- [ ] VOI1-23 (tests, S): The live end-to-end checks can no longer pass
- [ ] VOI1-24 (performance, S): Two workers poll HA and the scheduler every second, day and night
- [ ] VOI1-25 (dead-code, S): Dead code and leftovers
- [ ] VOI1-26 (design, S): voice-proxy has this home's entity names as defaults
- [ ] VOI1-27 (docs, S): Documentation that no longer matches the code

### Kubernetes and home infrastructure (INF1, P3)

- [ ] INF1-12 (bug, S): The offsite backup hides the cause of an unexpected error
- [ ] INF1-13 (design, S): `apply-runtime.sh` upgrades a release that Flux owns
- [ ] INF1-14 (bug, S): Prometheus Operator logs are always empty in the infra tools
- [ ] INF1-15 (docs, S): The infra catalog omits agent-host and describes an old setup
- [ ] INF1-18 (docs, S): Installation steps for the VPN and bb containers fail when followed
- [ ] INF1-19 (docs, S): Module READMEs describe behaviour that has changed
- [ ] INF1-20 (bug, S): `--help` prints source code or needs credentials, and a DNS script fails silently
- [ ] INF1-21 (dead-code, S): Unused version pins and one-off migration scripts remain
- [ ] INF1-22 (tests, S): The Flux variable test accepts variables that Flux does not provide

### CI, build and platform (CI1, P3)

- [ ] CI1-13 (performance, S): The repository cache for Android is not refreshed by merges
- [ ] CI1-14 (bug, S): Release reports leave out some failures
- [ ] CI1-15 (design, S): The fast path of `pr:merge` ignores several global inputs
- [ ] CI1-16 (bug, S): One failed `gh` call ends a long merge wait
- [ ] CI1-17 (bug, S): A second `mise run kubectl` dies when the first one finishes
- [ ] CI1-18 (bug, S): `sign-release.sh --help` prints source code
- [ ] CI1-19 (bug, S): `mise run coverage` crashes without a private nested checkout and prints fixed results
- [ ] CI1-20 (design, S): `home-deploy` is built and pushed to the same tag by every image job
- [ ] CI1-21 (bug, S): Token rotation compares a local-time stamp with a UTC one as text
- [ ] CI1-22 (workaround, M): VPN steps are copied between two workflows
- [ ] CI1-23 (dead-code, M): Leftovers of removed mechanisms in the CI code
- [ ] CI1-24 (docs, S): Outdated text about pins, promotion and Go
- [ ] CI1-25 (design, S): Two mise versions are pinned across the workflows
- [ ] CI1-26 (bug, S): GHCR cleanup may delete provenance of images that are kept

### Android: chat, assistant, scenarios (AND2, P3)

- [ ] AND2-13 (bug, S): Attachment errors are shown as "message was not delivered"
- [ ] AND2-14 (bug, S): Chat media files and outbox keys are never deleted
- [ ] AND2-15 (bug, S): The command palette stays empty after one failed load
- [ ] AND2-16 (bug, S): A link to an old message does not scroll to it and may cause a later jump
- [ ] AND2-17 (bug, S): Links at the end of a sentence include the punctuation
- [ ] AND2-18 (design, M): The scenario editor and use cases do not follow the shared design
- [ ] AND2-19 (dead-code, S): Unused chat route helpers

### Android: alarms, control (AND3, P3)

- [ ] AND3-08 (bug, M): The editor cannot recover from a revision conflict
- [ ] AND3-09 (bug, M): A failure of one system endpoint hides Access, Secrets and Assistant
- [ ] AND3-10 (bug, S): Background polling shows the refresh spinner and repeats errors
- [ ] AND3-11 (bug, M): Pull-to-refresh on Home does not reload alarms
- [ ] AND3-12 (bug, S): A past one-shot item cannot be re-enabled, or edited while disabled
- [ ] AND3-13 (design, M): A device command that is queued but never executed is not reported
- [ ] AND3-14 (bug, S): The voice profile chip hides failures
- [ ] AND3-15 (design, M): Volume and light sheets keep their own state
- [ ] AND3-16 (performance, S): The control hub ticks every second while Home is hidden
- [ ] AND3-17 (dead-code, S): Dead code in control, alarms and timers
- [ ] AND3-18 (design, S): Control has seven pass-through use cases that decision 63 forbids
- [ ] AND3-19 (workaround, M): Default favourites are chosen by the names of the owner's scenarios
- [ ] AND3-20 (tests, S): An alarm validation test has an empty body

### Android: VPN, secrets, settings (AND4, P3)

- [ ] AND4-11 (bug, S): The update dialog keeps an old progress text under the final result
- [ ] AND4-12 (bug, S): The VPN notification shows a connection time of 00:00 for the whole session
- [ ] AND4-13 (bug, M): Rotating the phone while the enrollment key is being created leaves "Bind" disabled
- [ ] AND4-14 (bug, S): The Secrets device screen hides its own loading indicator
- [ ] AND4-15 (bug, S): Starting without any network is reported as "Unknown" instead of "Offline"
- [ ] AND4-16 (bug, S): "Forget device" away from home turns off the tunnel it needs for the request
- [ ] AND4-17 (bug, S): Editing a token from an older app removes modules that the app does not know
- [ ] AND4-18 (design, M): Access and Secrets keep hand-made singleton stores that never reload
- [ ] AND4-19 (bug, S): Notification history keeps the time zone of the process start
- [ ] AND4-20 (dead-code, S): Unused states and fields
- [ ] AND4-21 (tests, M): The riskiest code in the group has no behavioural tests
- [ ] AND4-22 (docs, S): The Android README contradicts the code in four places

### Android: app, music, calls, push (AND5, P3)

- [ ] AND5-10 (bug, M): The app does not resynchronise a call after the watch stream reconnects
- [ ] AND5-11 (bug, S): Artwork that failed to load once stays missing for the whole track
- [ ] AND5-12 (bug, S): A phone without the `home` module keeps polling the player
- [ ] AND5-13 (performance, M): The media session and notification are rebuilt on every poll
- [ ] AND5-14 (bug, S): Every call leaves a WebRTC audio module unreleased
- [ ] AND5-15 (bug, S): Mini player buttons fail silently
- [ ] AND5-16 (bug, S): A restored activity may open its old notification link again
- [ ] AND5-18 (tests, S): The ABI check passes for an APK with no native libraries
- [ ] AND5-20 (dead-code, S): Unused code in the shared core, push, call and music
- [ ] AND5-21 (workaround, S): One-off data cleanups still run on every start
- [ ] AND5-22 (docs, S): The Android README contradicts the build and the code
- [ ] AND5-23 (bug, S): Cutting a name by UTF-8 bytes can split an emoji
- [ ] AND5-24 (tests, S): `FindPhoneTimingTest` never runs

### Station protocols and radio (STA2, P3)

- [ ] STA2-02 (bug, S): The motion accept thread spins when `accept` keeps failing
- [ ] STA2-03 (bug, S): One lost energy-scan reply blocks Zigbee scans and state polling until the radio restarts
- [ ] STA2-04 (bug, S): The Zigbee router and the firmware check each depend on one request whose reply is never retried
- [ ] STA2-05 (bug, S): Most Zigbee start failures are never retried
- [ ] STA2-06 (bug, S): Motion frames are sent too early when one PCM write is larger than 12 KB
- [ ] STA2-07 (docs, S): The README describes a motion allow-list deploy path that was removed
- [ ] STA2-08 (docs, S): The port-offset section gives the wrong number of ports
- [ ] STA2-09 (docs, S): The README code note for `api.proto` names a file that does not exist
- [ ] STA2-10 (dead-code, S): Four golden files of `pulsar-esphome` are read by nothing, and a fifth is a diverging copy
- [ ] STA2-11 (dead-code, S): Production code that only tests use, a duplicate benchmark binary and an unused dependency
- [ ] STA2-12 (design, S): `publish()` repeats the same block for seven entity kinds

### Station UI, updates, deploy, tools (STA3, P3)

- [ ] STA3-08 (bug, S): The installer copies wake word models without their thresholds
- [ ] STA3-09 (bug, S): Model deploy checks a recorder lock that nobody creates
- [ ] STA3-10 (bug, S): A failed Wi-Fi configuration leaves the other saved networks disabled
- [ ] STA3-11 (bug, S): The fortress rollback probably kills its own shell and may find no originals
- [ ] STA3-12 (docs, M): Release documentation describes a pipeline that no longer exists
- [ ] STA3-14 (docs, S): Tool READMEs give instructions that do not work
- [ ] STA3-15 (docs, S): Two documents name v28 as the running wake word model
- [ ] STA3-16 (dead-code, M): Leftover files and duplicated deploy logic
- [ ] STA3-17 (tests, S): The pairing sound script and its test can never run from a clean checkout
- [ ] STA3-18 (bug, S): Boot and restart scripts can leave a recovery service down or start it twice
- [ ] STA3-19 (design, S): `yandex-block.sh` writes a `chrony.conf` that the audit reports as drift
- [ ] STA3-20 (bug, S): One slow client blocks the metrics endpoint
- [ ] STA3-21 (bug, S): `dump-station.sh` targets a real-looking LAN address by default

### agent-host: core (SRV3, P3)

- [ ] SRV3-09 (bug, S): Voice failures hide the cause, and a failure after partial text is not spoken
- [ ] SRV3-10 (bug, S): The speaker loses its recap if the first turn after a rotation fails
- [ ] SRV3-11 (design, M): Runner and compaction state of deleted and retired sessions is never removed
- [ ] SRV3-12 (bug, S): Rewriting the CLI settings file is not atomic and discards a file it cannot parse
- [ ] SRV3-13 (dead-code, S): Dead code and settings that do nothing
- [ ] SRV3-14 (docs, S): README states three invariants the code does not keep

### mcp-gateway and shared chat (SRV4, P3)

- [ ] SRV4-09 (bug, S): The push relay breaks Cyrillic text and hides failed connections
- [ ] SRV4-10 (bug, S): `timer_resume` without an id fails when another timer is running
- [ ] SRV4-11 (bug, S): "All" operations report success after a partial failure
- [ ] SRV4-12 (bug, S): An interrupted API turn is run again after a restart
- [ ] SRV4-13 (bug, S): Any `[[` in an answer stops live text and cuts it on stop or failure
- [ ] SRV4-14 (bug, S): An alert that was not stored is still acknowledged
- [ ] SRV4-15 (bug, S): Telegram reports can be cut inside an HTML entity
- [ ] SRV4-16 (bug, S): A follower of a deleted chat waits without an end
- [ ] SRV4-17 (design, S): Uploaded files that are never sent are kept forever
- [ ] SRV4-18 (bug, S): A server error with a body over the logging cap is returned broken
- [ ] SRV4-19 (dead-code, S): Placeholder functions and unused code
- [ ] SRV4-20 (docs, S): READMEs give a wrong command, variable name, link and route list
- [ ] SRV4-21 (tests, S): The check runner test does not test what its name says

### Secrets, access, Windows logon, push (SRV5, P3)

- [ ] SRV5-04 (bug, S): A new enrollment code disables the current phone at once, contrary to the README
- [ ] SRV5-05 (docs, S): The "phone revoked" push waits for the next app request, not 30 seconds
- [ ] SRV5-06 (design, S): The step-up state file protects nothing, and its test cannot fail
- [ ] SRV5-07 (bug, M): phone-push reports a registry outage as success and drops transient failures
- [ ] SRV5-08 (bug, S): install.ps1 accepts account names that the provider rejects
- [ ] SRV5-09 (bug, S): apply-staged.ps1 leaves a mismatching DLL installed when there was no previous one
- [ ] SRV5-10 (bug, S): The documented retries of the staged update probably never run
- [ ] SRV5-11 (bug, S): fetch.sh runs `mise install` while building an error message
- [ ] SRV5-12 (bug, S): A grant without ttlSeconds fails when the operator maximum is below 180
- [ ] SRV5-13 (bug, S): A lost CAS race returns the stale version as currentVersion
- [ ] SRV5-14 (bug, S): load_or_create replaces a secret on any read error
- [ ] SRV5-15 (dead-code, S): Unused code in five modules
- [ ] SRV5-16 (design, M): The health check client and the wakegrant Purpose type are duplicated
- [ ] SRV5-17 (docs, S): The service READMEs disagree with the code in several places
- [ ] SRV5-18 (tests, S): A phone-push test depends on fixed sleeps

### Bulb (APP1, P3)

- [ ] APP1-08 (bug, S): Local audio adapts about three times slower than the constants say
- [ ] APP1-09 (bug, S): A healthy release can be rolled back and rejected forever after three short runs
- [ ] APP1-10 (bug, S): The scene runs in slow motion at low frame rates
- [ ] APP1-11 (bug, S): Windows `install` does not remove the lock screen task when it is turned off
- [ ] APP1-12 (bug, S): `install` ignores a broken config and reports success
- [ ] APP1-13 (bug, S): Windows `uninstall` can leave the program on disk and still say "uninstalled"
- [ ] APP1-14 (bug, S): HUD connection errors are never written to the log
- [ ] APP1-15 (tests, M): Three Bazel tests never run in CI, and GPU tests pass without testing anything
- [ ] APP1-16 (tests, S): The Android native test covers part of the JNI exports, and the asset test misses the spill shader
- [ ] APP1-17 (performance, S): The logon provider DLL is downloaded in full on every update check
- [ ] APP1-18 (performance, M): The macOS media poll starts two to four processes every second
- [ ] APP1-19 (dead-code, S): `render.max_scale` is a setting that does nothing, and several functions have no production caller
- [ ] APP1-20 (dead-code, S): The old Windows host `native/` is replaced by the engine but still kept, without CI
- [ ] APP1-21 (bug, S): The engine log always says version 0.1.0
- [ ] APP1-22 (docs, S): README and code notes disagree with the code in three places

### code-index, bb plugins, currency bot (APP2, P3)

- [ ] APP2-12 (bug, S): `status` and `stop` with children see only one page of 200 threads
- [ ] APP2-13 (design, S): Dispatcher records are never deleted and contain whole prompts
- [ ] APP2-14 (bug, S): Parallel spawns can exceed `workerLimit`
- [ ] APP2-15 (bug, S): Short answers lose underscores in identifiers
- [ ] APP2-16 (docs, S): Two different default reminders, one for a retired role
- [ ] APP2-17 (design, S): A failed currency fetch or Telegram send is not retried
- [ ] APP2-18 (performance, M): SQLite calls block async worker threads
- [ ] APP2-19 (tests, S): Currency tests do not cover what the README says
- [ ] APP2-20 (dead-code, S): Leftover code and stale docs in the currency bot
- [ ] APP2-21 (bug, S): The profile switcher can do nothing and hides its errors
- [ ] APP2-22 (dead-code, S): Unused UI components and dependencies in `bb-profiles`
- [ ] APP2-23 (bug, S): `code-index` leaves out imported types from crates with a hyphen in the name
- [ ] APP2-24 (bug, S): `code-index show` does not suggest nested files without an extension

### Station controller (STA4, P3)

- [ ] STA4-05 (bug, S): Auto update can restart the speaker during a call
- [ ] STA4-06 (bug, S): A failed manual retry forgets that a release was rolled back
- [ ] STA4-07 (bug, S): A read error on `state.conf` silently resets all settings
- [ ] STA4-08 (bug, M): HA timers are not cleared when the link to HA is lost
- [ ] STA4-09 (bug, S): Media announcements are counted as finished but never as started
- [ ] STA4-10 (bug, S): The local stop phrase does not know the wake word «Рикардо» (Ricardo)
- [ ] STA4-11 (dead-code, S): Parameters, results and dependencies that nothing uses
- [ ] STA4-12 (docs, S): The voice and architecture docs describe older code
- [ ] STA4-13 (design, M): State that is derived in many places, and contracts kept as strings and positional flags

### Documentation and shared packages (DOC1, P3)

- [ ] DOC1-05 (bug, S): `home-deploy` has its own Go duration parser that accepts negative values and panics on large ones
- [ ] DOC1-06 (design, M): The container healthcheck is copied across the services
- [ ] DOC1-07 (design, S): Bearer comparison is written by hand in mcp-gateway and twice in agent-host
- [ ] DOC1-08 (dead-code, S): The version manifest that STATE.md points to is partly unused and out of date
- [ ] DOC1-09 (docs, S): The merge documentation still describes promotion of PR artifacts
- [ ] DOC1-10 (docs, S): Two documents say the tunnel publishes only Nexus, but it also publishes the Flux Receiver
- [ ] DOC1-11 (docs, S): The intercom authentication description is from before app modules
- [ ] DOC1-12 (docs, S): Decisions 22 and 23 describe a separate infrastructure bot that is not used
- [ ] DOC1-13 (docs, S): Smaller stale facts in the documents
- [ ] DOC1-14 (design, M): `home-clients` is in the shared packages with one consumer
- [ ] DOC1-15 (dead-code, S): `home-telemetry` declares a test dependency it does not use
