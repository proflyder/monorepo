# HA voice control for Midi

HA Assist config for the station: custom sentences, intent scripts, the audio
executor for alarms, music routing, the komp PC and the assistant dashboard.
The Russian phrases live in `custom_sentences/ru/*.yaml`; this file quotes one
example per command family, with an English gloss. Facts: `docs/STATE.md`;
commands: `docs/OPERATIONS.md`.

## Routing

Pipeline «Рикардо» (the wake word name) uses `conversation.assistant` with
`prefer_local_intents: true`, so local commands win and work without the
assistant or the internet:

| Family | Example | Handled by |
|---|---|---|
| Station | «включи блютуз», «включи гейтвей» | `rest_command` to the station HTTP `:8099` |
| Volume | «громче», «громкость 3», «громкость 25» | `media_player.volume_set` (1 to 10 is a scale, 3 becomes 0.3; from 11 it is percent, with or without the word) |
| Playback | «пауза», «продолжи», «следующий трек» | MA player of Pulsar, local next/previous |
| Lights | «включи лампу», «светильник», «ленту» | local `StationLightOn/Off` |
| Scenarios | «я сел работать», «блэкаут» | `script.scenario_run` with label «Сел работать» / «Блэкаут» |
| Voice profile | «рабочий профиль», «личный профиль», «какой профиль» | `input_select.ricardo_voice_profile` |
| Music | «включи музыку», «включи любимое», «включи песню X», «второй», «что играет» | music cascade below |
| Currency | «курс доллара», «курс валют» | `script.currency_rates` to currency-bot `GET /api/latest` |
| Alarm stop/snooze | «стоп», «отложи будильник» | local `StationAlarmStop` / `StationAlarmSnooze` |
| Time | «поставь будильник …», «поставь таймер …», «напомни …» | `StationTimeRoute*` forwards to the assistant |
| Notes | «запомни …», «покажи заметки» | `todo.notes` |
| Komp PC | «включи комп», «заблокируй комп», «комп включён», «включи подсветку компа» | `Komp*` intents, see below |
| Cancel | «отмена», «отмени», «передумал» | local `StationCancel`, silent |

A command that recognition got slightly wrong matches nothing here and goes to
voice-proxy, which repairs it and asks HA again before the assistant
([command repair](../../../solutions/voice-proxy/README.md#command-repair)). Add
misheard words to its vocabulary, not to the sentences.

HA never parses time. `StationTimeRoute*` (`custom_sentences/ru/station_time.yaml`)
catches alarm, timer and reminder phrases before the built-in
`HassMediaSearchAndPlay` and hands them to the assistant, which calls the
mcp-gateway tools: first `time_now`, then `alarm_set` / `timer_set` /
`reminder_set` with an absolute RFC3339 time. Only parameterless instant
commands (stop, snooze) stay local, so they work when the assistant or the
network is down.

A local intent cannot keep the microphone open. When the assistant answers such
a phrase with a question, `script.assistant_time_route` returns an empty text
(no TTS) and `script.assistant_follow_up` asks the question through
`assist_satellite.start_conversation`. It does so only while the satellite is
`processing`, so a `conversation.process` call over HTTP never makes the station
speak.

The voice profile changes only free speech (personal or work instance); local
household commands work in both. There is no auto-revert; HA restores the last
value after a restart, and the first start is «Личный» (personal). The station
ring colour follows the profile (Violet personal, Blue work) through automation
`voice_profile_station_color`, which sets
`select.iandeks_stantsiia_midi_voice_color` on profile change, HA start and
when the station select comes back. Pulsar provides the "Voice color" select;
`light.ring`/`led_show` are useless for this because the firmware's voice state
overrides them during LISTENING.

Cancel inside a follow-up: when the assistant's answer ends with a question,
HA sets `continue_conversation=true` and the next run skips
`prefer_local_intents` (`_intent_agent_only`), sending «отмена» straight to the
agent. voice-proxy (`solutions/voice-proxy`, `domain/cancel.rs`) therefore
intercepts the exact normalised phrase in the last user message and returns an
empty SSE/JSON completion. HA answers `action_done` without TTS;
`processed_locally` stays `false` because the answer formally came from the
conversation agent. The station's built-in command model has no «отмена», so
it is not recognised mid-call without a new wake word.

Training scenarios run from the app (HA label `scenario`):
`script.wake_false_alarm` presses
`button.iandeks_stantsiia_midi_wake_lozhnoe_srabatyvanie` and marks the last
wake within 10 minutes as false; `script.wake_missed` presses
`button.iandeks_stantsiia_midi_wake_ne_uslyshala` and saves the last 30 s of
the station microphone as a missed wake. Press it within about 20 s of an
unanswered wake, while the moment is still in the window.

Currency answers are in tenge: «купить» (buy) reads the `sell` field (the rate
you buy at), «продать» (sell) reads `buy`. USD gets 1 decimal, RUB 2, with a
decimal comma; a snapshot older than 3 h adds «Данные от HH:MM» (data as of).
Any API error is only «Не удалось получить курс.» (could not get the rate).

## Built-in HA intents

In HA 2026.11 a custom sentence always beats a built-in intent
(`recognize_best` with `best_metadata_key`). A collision happens when a phrase
from our domain matches none of our templates: a built-in `Hass*` takes it,
targets the satellite area's media player and fails with `failed_to_handle` or
bypasses Spotify and the scheduler. So the forms from the Russian
`home-assistant/intents` templates for pause, resume, next/previous, volume
(level 1 to 10, percent, "by N percent"), timers (start, cancel, all timers,
pause, status, add N minutes) and music search are duplicated in our sentences.
`BUILTIN_COLLISIONS` in `test_custom_sentences.py` pins phrases and expected
intents.

Left to built-ins:

- a bare «включи битлз» (play the Beatles, `HassMediaSearchAndPlay`): a
  `<play> {query}` template of ours would steal `HassTurnOn` by device name,
  because custom always wins;
- films, series, podcasts and shows: not the music domain;
- `HassMediaPlayerMute`/`Unmute`, weather, time, date, lights by name or area,
  `HassLightSet`, shopping lists, `HassBroadcast`;
- a delayed command like "turn off the light in 5 minutes" (`HassStartTimer`
  with `conversation_command`), which works only if the satellite announces
  timer support.

## STT and resilience

- Primary STT is **GigaAM v3 CTC int8** (`wyoming-onnx-stt`, `:10305`,
  `stt.onnx_asr`, CPU, ru); Whisper `medium-int8` (`:10300`) is the fallback.
  GigaAM was picked after real Whisper errors on "photosynthesis", where it got
  the saved WAVs right.
- The assistant's voice prompt
  (`projects/home/kubernetes/agent-host/personal/instance/prompts/voice.md`)
  keeps answers to 1 or 2 sentences / 180 characters and repairs garbled words.
- voice-proxy (`:8643`) strips URLs, Markdown and quotes before Piper.
- Automation `assist_satellite_responding_watchdog` reloads the ESPHome config
  entry after 90 s if the satellite hangs in `responding` (only when no alarm
  rings). The state lasts for the whole speech, and `speak_text` accepts 500
  characters, so the window must stay longer than that.

## Station control

- HTTP control on the station at `0.0.0.0:8099`, `Authorization: Bearer
  <control-token>`; endpoints `GET /status`, `POST /gateway/on|off`.
- The token is `/data/quasar/ble-gateway/control-token` (0600) on the station
  and `station_control_bearer` (the full `Bearer ...`) in HA `secrets.yaml`.
- The Bluetooth phrases switch Pulsar's "Bluetooth speaker" entity
  (`switch.spalnia_iandeks_stantsiia_midi_bluetooth_speaker`). It stays on until it is
  switched off; a new phone can pair for two minutes. Discoverable Bluetooth can
  knock out Wi-Fi/HA on the combo chip. `Station-Gateway` stays the emergency
  channel. Gateway on/off controls a manual 15-minute BLE window.

Fill the secret without printing the token:

```bash
TOKEN=$(adb -s 192.0.2.13:5555 shell cat /data/quasar/ble-gateway/control-token)
curl -H "Authorization: Bearer $TOKEN" http://192.0.2.13:8099/status
```

Then put `station_control_bearer: "Bearer <token>"` into `secrets.yaml` and
restart HA.

## Music

Volume: `volume_mode=sync_spotify` plus Web API volume. The Spotify slider
changes MA/Pulsar; voice volume changes MA/Pulsar and the Spotify app.
`spotify_connect_set_volume` first runs a local `media_player.volume_set`,
then the optional Spotify Web API call; a Spotify error (429, token) does not
block the local volume. A new command replaces one that still waits for Spotify
(`mode: restart`). ASR aliases `грокость`/`громкасть` and
`громкая стрима` map to 3.

```text
play song X
  → custom sentence {media_type} {query}
  → script.music_play_query
      → script.music_search
          → Spotify Connect: Spotify Search API
          → Music Assistant: music_assistant.search
      → top-1 → script.music_play_uri
      → input_text.music_candidates (top-2 for "the second one")
  → answer: playing / 429 / auth / device / no_results
```

- The default route is Spotify Connect. `route` accepts, case-insensitively,
  `spotify`, `spotify connect`, `spotify_connect`, `connect` and `ma`,
  `music assistant`, `music_assistant`; empty means Spotify. An unknown value
  returns `status: invalid_route` before any call.
- Music Assistant is used only with an explicit `route: ma` or when Spotify is
  unavailable (`music_search` on a token error/401, `music_play_query` on
  `auth_error`/`device_unavailable`); the answer then has `fallback: true` and
  `fallback_reason`. The answer's `route` is the actual route.
- `music_play_uri` with an empty `route` picks by URI (`spotify:` to Connect,
  otherwise MA). Spotify playlists are searched with `media_type: playlist`
  (empty items skipped, the owner counts as author) and play as `context_uri`.
  `music_play_favorites` also defaults to Spotify and falls back to the MA
  playlist on `connect_fail`.
- On the MA route `ok` means the player reported `playing` within 10 s; HA does not
  pass on an error of `music_assistant.play_media`.
- Connect keeps the source; MA switches to the MA queue. Do not mix them.
  Liked Songs on Connect goes Spotify Web API, Sendspin, Pulsar; token, URL and
  context are in `secrets.yaml`.
- In the Spotify branch of `music_search`, read fields with
  `content.get(...).get('items')`: `.items` on a dict is the method.
- Search never invents URIs; a 429 gets a spoken answer.

`music_queue_build` builds a queue from a list of queries (list or one per
line, up to 50, duplicates dropped). Each query goes to Spotify Search; the
first track found starts at once (`spotify_play_track`), the rest are added
with `POST /v1/me/player/queue` (`spotify_queue_add`). Spotify returns some
track for any query, so the result is checked against the query, ignoring
case, punctuation, ё/е and Cyrillic/Latin (simple transliteration); words
match whole or by a common prefix of 4+ letters. An "artist - title" query
needs both halves to match at least half; otherwise 60% of the query words.
A weak hit is skipped and the next of three is checked; if none fits, the
query goes to `missed` with reason `low_confidence` and a `candidate`. A 429
waits `Retry-After` (at most 10 s) and retries once. After 60 s the remaining
queries go to `missed` with reason `time_budget`, to stay inside agent-host's
`tool_timeout_sec=90`. The assistant uses this for "queue N Christmas songs",
finding the list with web search instead of asking the owner.

## Scenarios: native scheduler definitions

«Блэкаут» (blackout) and «Сел работать» (work mode) are
`home.v1.ScenarioService` definitions: the scheduler stores them and
`ha-scenario` runs their `catalog` steps from the live HA catalog. Voice does
not pick lights or write definitions: `script.scenario_run` calls
`ListScenarios`, finds the scenario by exact label (case-insensitive) and
queues one `RunScenario` with an idempotency key from `context.id`. The
script returns `status` (`ok` or `error`) and an error `code`, because HA reports
a finished script to the assistant as a success either way. `ok` means the run
is queued, not that the lights have changed. Both intents speak this result, so a
failed or unconfirmed run is not announced as done. Every error before or in the
`RunScenario` call also logs a `system_log` warning; no guessed id, no HA actions.

The script also checks the current HA state of the scenario's `catalog` steps,
because HA accepts a service call for a device without power. Unreachable devices
come back as friendly names in `offline`; the key is absent when all are
reachable. The run is still queued for the rest. If every device is offline the
result is `error` / `all_offline`, so no caller can take it for a success. The run
is queued in that case too: a `speak` step still works and the history shows the
failure.

Traps:

- The state rule copies `available` of the ha-bridge catalog: `unknown` is normal
  for a button never pressed and a scene never activated, but means offline for
  `light`, `switch` and `script`. Change both together.
- Synthetic entries (`toggle.*`, `volume.*`, `action.*`) are not HA entities, so
  the script cannot check them. They count as reachable; the executor checks them.
- The Xiaomi integration names a light «Лампа  Light». The script drops the trailing
  `Light`, because the name is spoken.
- With `continueOnError: false` the executor stops at the first offline device,
  so later reachable devices do not switch either. Both seeded scenarios set `true`.
- HA notices a lost device only on its next poll. Just after a power cut the
  answer can still be the normal one.

The sentences also accept what speech recognition makes of a quick «я сел»
(«весел работать», «все сел работать») and a correction before the phrase («нет,
я говорю …»). They have no wildcard, so a longer sentence that contains the
phrase goes to the assistant, whose voice prompt runs the scenario when the
words are close enough.

```text
«блэкаут» → StationBlackout → script.scenario_run(label="Блэкаут")
  → ListScenarios → RunScenario → scenario.fire (scenario queue)
  → ha-scenario → catalog turn_off ×3
```

Definitions and the idempotent seed: `projects/home/kubernetes/scheduler/scenarios/`
(`blackout.json`, `work_mode.json`, `seed.mjs`). The seed creates only
scenarios missing by label and never overwrites existing ones, so the owner can
edit them in the app. Work mode sets the strip, bedside lamp and monitor light
to 100%, 2816 K on the strip and 2800 K on the others (the monitor light
supports only `color_temp`), plus `effect: Day` on the lamp. Native scenarios
are not in the `ha-control` catalog (`GET /v1/catalog` is built from HA only),
so the app's Scenarios section shows them only once a client reads
`ScenarioService`; for now it lists HA scripts labelled `scenario`
(`wake_false_alarm`, `wake_missed`).

## Komp (Windows PC)

Wake-on-LAN power on, shutdown and lock over restricted SSH, state by ping.
Windows setup and checks: `projects/home/windows-pc/README.md`.

```text
binary_sensor.komp_v_seti   command_line ping, every 10 s
binary_sensor.komp_razblokirovan
                            command_line SSH status, every 30 s, only when the PC is up
                            device_class lock: on = unlocked
switch.komp                 template switch, state = ping sensor
  turn_on  → shutdown requested < 60 s ago and the PC is up:
               script.komp_cancel_shutdown, nothing else
             otherwise, if off or shutting down:
               rest_command.wakegrant_issue (logon, best effort)
             → wake_on_lan.send_magic_packet (mac from !secret komp_mac)
  turn_off → script.komp_shutdown
script.komp_shutdown        → input_datetime.komp_off_requested = now()
                            → shell_command.komp_shutdown (SSH: shutdown)
script.komp_cancel_shutdown → shell_command.komp_cancel_shutdown (SSH: cancel)
script.komp_lock            → sensor on and SSH target set → shell_command.komp_lock
                            → after 3 s update binary_sensor.komp_razblokirovan
script.komp_unlock          → sensor on → rest_command.wakegrant_issue_unlock
button.komp_lock / komp_unlock → the scripts above
binary_sensor.komp_podsvetka
                            command_line SSH light-status, every 60 s, only when the PC is up
switch.komp_light           case lighting; unavailable when the PC is off or the state is unknown
script.komp_light           → sensor on → shell_command.komp_light_on / _off
                            → update binary_sensor.komp_podsvetka
                            returns ok | failed | offline
```

```text
KompOn      sensor on and shutdown requested < 60 s ago → switch.turn_on, "cancelled"
            sensor off, or shutdown requested < 5 min ago → switch.turn_on, "turning on"
            otherwise "already on", no action
KompOff     shutdown requested < 2 min ago → "already shutting down", no second SSH
            otherwise sensor on → script.komp_shutdown; sensor off → "already off"
KompUnlock  sensor on → script.komp_unlock; sensor off → "off", no grant, no WoL
KompLock    sensor on → script.komp_lock; sensor off → "off", no SSH
KompStatus  sensor on and shutdown requested < 5 min ago → "shutting down"
KompLightOn / KompLightOff → script.komp_light, speaks its result
KompLightStatus            → speaks the lighting sensor
```

Ping stays `on` for 1 to 2 minutes after `shutdown /s /t 60`, so the sensor
alone is not enough: `script.komp_shutdown` writes a timestamp to
`input_datetime.komp_off_requested` before SSH, and the intents treat a recent
request as "shutting down". "Turn on" within those 60 s cancels the shutdown;
later it sends the wake packet to a PC that is going off. HA renders the speech
after the action, so the intents decide first and speak the result of the action. Voice power-on always goes
through `switch.komp.turn_on` so a wakegrant grant is issued. Cancel must come
within 60 s; `shutdown /a` with nothing scheduled fails silently.

`command_line` cannot join `!secret` with text, so the whole ping command with
the address is `komp_ping_command` in `secrets.yaml`. The `echo 1 || echo 0`
wrapper keeps the sensor from staying `unknown` when the host is down.
`shell_command` templates cannot read secrets, so `user@host` comes from
`input_text.komp_ssh_target` (`initial: !secret komp_ssh_target`), the same
pattern as `scheduler_endpoint`. The SSH key and known_hosts live outside Git
in `/config/.ssh/komp_ed25519` and `/config/.ssh/komp_known_hosts`.

### wakegrant one-time logon

`switch.komp.turn_on` (only when the PC is off or shutting down) first calls
`rest_command.wakegrant_issue` (`POST {wakegrant_endpoint}/v1/grants`,
`{"machine":"komp","purpose":"logon","ttlSeconds":180}`), then sends WoL. The
grant step has `continue_on_error: true`: if wakegrant is down the PC still
boots to the normal logon screen (fail closed). `purpose` separates the cases:
a logon grant lives 180 s and only works for a cold logon; an unlock grant
(`KompUnlock`, `ttlSeconds` 60) only unlocks a running PC. A new grant replaces
an old one only within its (machine, purpose) pair. The PC's logon component
redeems the grant through `/v1/challenge` and `/v1/claim`
(`packages/contracts/wakegrant/PROTOCOL.md`); unlock uses a long-poll
`/v1/claim` with `{"purpose":"unlock","waitSeconds":…}` so the command reaches
a PC that already holds a request.

Lock over SSH runs in the OpenSSH service session, so `komp-power.ps1 lock`
starts the task `\Home\KompLock` (created by
`projects/home/windows-pc/install-lock-task.ps1`) instead of calling
`LockWorkStation` directly.

A PC without the `light-*` words or without the helper answers with an error,
so the sensor becomes `unknown` and `switch.komp_light` unavailable. Nothing else
depends on it, so HA and the PC can be updated in either order.

`switch.komp` is a plain switch without role labels. The ha-control catalog
takes every visible switch and button
(`solutions/ha-bridge/crates/ha-bridge/src/catalog/`), so komp shows up on the
app's Home tab as a normal on/off. `button.komp_lock`/`button.komp_unlock`
have no registry device, so the app groups them with `switch.komp` by the
shared `komp` entity_id prefix. `CONTROL_TOGGLES` publishes `switch.komp_light`
as `toggle.komp_light` next to the lock, in the room of `switch.komp` and hidden
while the PC is off. The template entities set `default_entity_id`
because the Cyrillic name gives no stable slug.

## Alarms, timers, reminders, notes

`home.v1.SchedulerService` is the source of truth, not local todo or timer
helpers. HA is only the audio executor.

```text
voice / Android
  → home.v1.SchedulerService (SQLite, durable outbox)
  → event on queue home
  → ha-bridge (Connect JSON, lease/ack)
  → script.alarm_start | script.schedule_announce | script.alarm_stop
  → Pulsar / MA / TTS
```

ha-bridge passes `source_id`, `event_id`, `label` and `kind` to
`alarm_start`, which stores them in `input_text.scheduler_active_*`;
`alarm_stop` clears them. Voice snooze and stop target that schedule id. If
the bridge has not passed an id yet, they look for the active window
(`activeOccurrenceUnix`/`activeUntilUnix`) and never guess when it is
ambiguous.

The ring state (`alarm_ringing`, `scheduler_active_*`, `alarm_previous_*`) has no
`initial`, so HA restores it as a whole. `alarm_loop` does not survive a restart:
automation `alarm_recover_after_restart` starts it again while the scheduler
reports the alarm as active or does not answer, and clears the ring otherwise.
`alarm_start` saves source, volume and playback only when nothing rings yet, so a
second alarm does not overwrite them.

The HA client speaks Connect JSON:

```text
POST {scheduler_endpoint}/home.v1.SchedulerService/{RPC}
Authorization: Bearer <token>
Content-Type: application/json
Connect-Protocol-Version: 1
```

Fields are protobuf JSON: lowerCamelCase, `int64` as a decimal string, enums
by name (`SCHEDULE_KIND_ALARM`, `REPEAT_KIND_WEEKDAYS`, ...). Requests are
built with `to_json` and responses read from `content`/`status`; a Connect
error (`code`/`message`) never turns into success speech.

Voice operations:

- Create: the assistant through the mcp-gateway time tools (`alarm_set`,
  `timer_set`, `reminder_set`), which call `CreateSchedule`/`StartTimer` with
  `kind`, the IANA timezone from `MCP_TIMEZONE`, local `WallTime` and
  `REPEAT_KIND_*`. HA has no scripts for this.
- List, update, cancel, delete: `alarm_list`, `alarm_update`, `alarm_cancel`,
  `alarm_delete`, `timer_list`, `timer_cancel`.
- Snooze: `SnoozeSchedule` (9 minutes); the scheduler sets STOP plus a delayed
  FIRE. After 200 the script waits up to 3 s for `alarm_ringing` to clear. If
  the **same** captured schedule/event still rings, it calls only the local
  `alarm_stop` and says the ring was stopped locally without executor
  confirmation. A different or new ring is never silenced. On an API error it
  says the snooze is unconfirmed: with a lost response the server may have
  applied it.
- Stop: `StopSchedule` plus the same bounded 3 s check; local `alarm_stop` only
  for the same captured schedule/event. With a new ring it says another ring is
  active. With no ring and "not found" from the scheduler it stops only the
  music and says so. Speech distinguishes success, local stop, "no longer
  active" and API error.
- Delete a note: an exact text wins, several matches delete nothing and are read
  out; completed notes are ignored.

The `/assistant-schedules` dashboard («Помощник», "Assistant") has no forms or
editors for alarms, timers and reminders: they would be parallel writers. Those
sections only point to the app and voice. Notes stay in `todo.notes` and are
editable there.

Limits:

- No recurring reminders (the contract allows one-shot only).
- Voice does not create `REPEAT_KIND_CUSTOM` with arbitrary days; Android and
  the API can.
- Phone notifications are a separate delivery channel, not part of the
  scheduler.
- `schedule_announce` is one-shot: STOP of a timer or reminder does not cut an
  announce that already played; the bridge closes the event as skipped.
- Volume, source restore, ringtone and TTS stay in HA/Pulsar. The ringtone
  `www/alarm_ringtone.wav` is private and outside Git (restore it from
  `secrets/local/`); `alarm_loop` repeats it until stop.

## HA configuration

`input_text.scheduler_endpoint`, `currency_bot_endpoint`, `wakegrant_endpoint`
and `komp_ssh_target` take `initial: !secret …`, not literals. HA restores a
helper only when it has no `initial`, so state that must survive a restart (voice
profile, music route, alarm volume, ring state) must not have one. On a new HA a
select starts with its first option and a number with its minimum: set the alarm
volume once. Endpoints are LAN base URLs of the NodePorts without a path or
trailing slash (scheduler `30098`, wakegrant `30130`). Tokens come only from
`!secret` bearers, never from speech, templates or docs.

`secrets.yaml` (never committed):

```yaml
scheduler_endpoint: "http://<scheduler-node>:30098"
scheduler_bearer: "Bearer <scheduler-token>"
currency_bot_endpoint: "http://<k3s-node>:<CURRENCY_BOT_NODE_PORT>"
currency_bot_bearer: "Bearer <currency-bot API_TOKEN>"
station_control_bearer: "Bearer <control-token>"
station_base_url: "http://<station>:8099"
spotify_token_payload: "<form body that exchanges the refresh token for an access token>"
spotify_play_url: "https://api.spotify.com/v1/me/player/play?device_id=<station device id>"
spotify_liked_payload: "<JSON body that starts Liked Songs>"
komp_mac: "AA:BB:CC:DD:EE:FF"
komp_ssh_target: "<user>@<host>"
komp_ping_command: "ping -c 1 -W 1 <host> >/dev/null 2>&1 && echo 1 || echo 0"
wakegrant_endpoint: "http://<k3s-node>:30130"
wakegrant_bearer: "Bearer <issuer_token>"
```

Every key is required: a `!secret` with a missing key stops HA from loading the
config, so add secrets before the includes.

`configuration.yaml` lives only inside HAOS; add the includes once by hand:

```yaml
intent_script: !include intent_scripts.yaml
rest_command: !include rest_commands.yaml
input_select: !include input_select.yaml
input_datetime: !include input_datetime.yaml
input_boolean: !include input_boolean.yaml
input_number: !include input_number.yaml
input_text: !include input_text.yaml
template: !include templates.yaml
wake_on_lan:
command_line: !include command_line.yaml
shell_command: !include shell_commands.yaml
lovelace:
  mode: storage
  dashboards:
    assistant-schedules:
      mode: yaml
      title: Помощник
      icon: mdi:calendar-clock
      show_in_sidebar: true
      filename: schedules_dashboard.yaml
```

## Delivery

`ha-config-sync` delivers the files in this directory (except README, tests
and `sync.yaml`): the image is built from `projects/home-assistant/ha-voice`,
Flux rolls it out, and the service compares files over SSH with
`/mnt/data/supervisor/homeassistant` on HAOS, applies changes, checks the
config, reloads the affected domains and rolls back on error.
`shell_commands.yaml` needs a restart, the rest a reload; the frontend rereads
`schedules_dashboard.yaml`. `sync.yaml` lists files and actions;
`test_sync_manifest.py` checks it. Never copy files by hand or write into HAOS
from the host.

Emergency manual path (only if `ha-config-sync` is down): copy the files to
`/mnt/data/supervisor/homeassistant` via `ssh -F ~/.ssh/home-lab/config haos`
(keep backup copies next to them), then Developer Tools, YAML, Check
configuration, and reload the domains or restart. Once the service is back, its
next cycle compares against the repository again.

Pause sync only through Git: set `SYNC_MODE=observe` (keeps measuring drift,
writes nothing) or `replicas: 0` in
`projects/home/kubernetes/ha-config-sync/manifests/deployment.yaml` and merge.
Do not change the live Deployment with `kubectl`; Flux reverts it.

## Checks

```bash
python3 -m unittest discover -s projects/home-assistant/ha-voice -p 'test_*.py' -v
```

`script_runner.py` executes the real script sequences and intents against fake
states and services; `test_script_behaviour.py` uses it for whole flows.
The tests never call live HA or the scheduler: Jinja renders with a fixed
timezone and Connect responses are dictionaries. `test_custom_sentences.py`
routes phrases through the real `custom_sentences/ru/*.yaml` (30+ time phrases
go to `StationTimeRoute*`, never to the built-in media search; ring commands
stay local). `test_scheduler_contract.py` covers the Connect JSON contract and
truthful speech. A manual
smoke is `conversation.process` in HA with one phrase per family from the
table above.
