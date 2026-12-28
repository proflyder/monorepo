# ha-bridge

Home Assistant executors for the durable scheduler `home.v1.SchedulerService`.
One crate `crates/ha-bridge`, three binaries (images via `rust_service_image`,
each with `-healthcheck`):

- `ha-bridge`: executor of queue `home` (alarms, reminders, timers);
- `ha-control`: the catalog `GET /v1/catalog`, the station player API and the
  executor of queue `control`;
- `ha-scenario`: executor of queue `scenario`.

`testdata/events/*.json`, `testdata/ledger/v1.json` and `testdata/catalog/**`
are frozen golden vectors the Rust tests read as is. Home instance:
`projects/home/kubernetes/scheduler/`.

## Boundaries

- The scheduler owns schedules, timers, occurrence state, lease/ack and
  queues. The bridge stores no schedules and has no database.
- Home Assistant performs only the side effect: ring, chime, TTS, stop.
  Volume, source restore, media player and TTS stay in HA/Pulsar.
- The phone only manages server state; it is not an executor and owns no
  alarms.
- The bridge talks only to the scheduler domain API. No MCP, no LLM, no
  assistant integration; MCP is the shared `solutions/mcp-gateway`.
- `ha-bridge` has no listening port and no unauthenticated entry point.
- Never run a second executor on the same schedules. Rollback: stop the bridge
  (leases expire and unacked events come back), bring back the previous
  executor, stop the current sound if needed. Keep the ledger; it only
  suppresses repeats.

## ha-bridge: alarms, reminders, timers

```text
scheduler (SQLite durable outbox)
  │  Connect JSON POST /home.v1.SchedulerService/ListDueEvents  (queue="home")
  │  Authorization: Bearer <scheduler service token>
  ▼
ha-bridge  ──►  Home Assistant REST
  │  POST /api/services/script/turn_on          (Bearer <HA token>)
  │  entity_id: script.<configured>
  │  variables: label/kind/message/chime/event_id/source_id
  ▼
Connect JSON POST /home.v1.SchedulerService/AckEvent
  DELIVERED only after a 2xx from HA; FAILED only for events that can never run
```

Loop in execute mode:

1. `ListDueEvents(consumer_id, queue, lease_seconds, limit)`: one bounded
   batch, always with an explicit queue (an empty queue means all queues, so
   the bridge never sends one).
2. Within a batch, events are ordered by source, then `due_unix`; with equal
   due, `STOP` runs before `FIRE`. Processing is sequential.
3. Per event: allowlist check, optional receipt ledger check, HA call, ledger
   write, then `AckEvent`.
4. `BRIDGE_POLL_INTERVAL` (default 1 s) between batches; lease errors back off
   exponentially up to `BRIDGE_MAX_BACKOFF`.

| Event | Script (default) | Variables |
| --- | --- | --- |
| `FIRE`, `SOURCE_KIND_ALARM` | `alarm_start` | `label`, `kind`, `event_id`, `source_id` |
| `FIRE`, `SOURCE_KIND_TIMER` / `REMINDER` | `schedule_announce` | `message`, `chime=true`, `label`, `kind`, `event_id`, `source_id` |
| `STOP`, alarm, source is this bridge's active alarm | `alarm_stop` | `reason=scheduler_stop`, `label`, `kind`, `event_id`, `source_id` |
| `STOP`, alarm, other or unknown source | none | `ACK_OUTCOME_SKIPPED` |
| `STOP`, timer/reminder | none | `ACK_OUTCOME_SKIPPED`: a one-shot announce cannot be stopped safely with a global stop |
| `TASK`, `SCENARIO`, unknown kind/action, foreign queue | none | `ACK_OUTCOME_FAILED` |

The scripts live in `projects/home-assistant/ha-voice/scripts.yaml`; their
names are configurable and nothing beyond these fields is assumed. An event
never chooses a service or entity: the script comes only from config.
`payload_json` (up to 16 KiB) is not read today; any future executor must treat
it as data, never as a service or entity choice. `schedule_announce` has
`mode: restart`, so a new announce replaces the previous one.

Snooze creates a delayed `FIRE` on the server and STOP arrives as a control
event. The bridge **never calls** `alarm_snooze`: snooze belongs to the
scheduler, otherwise HA would hold a second schedule.

`alarm_stop` in HA is global, so STOP is allowed only for an alarm event whose
`source_id`, occurrence and due order match the active alarm this bridge
started. The active source with the FIRE's `occurrence_unix` and `due_unix`
is kept in the receipt ledger (`activeAlarm`) and restored after a restart. A
late STOP from an old occurrence, or from before the active FIRE (e.g. after a
snooze re-fire), does not stop the new ring; comparisons use scheduler values
only, never the bridge's wall clock.

`SOURCE_KIND_TASK` events (generic tasks) are not HA actions: the bridge never
leases `tasks` (`BRIDGE_QUEUE=tasks` is rejected at start), and a task event in
`home` ends as `ACK_OUTCOME_FAILED` without an HA call.

### Delivery semantics

- **At least once.** `ACK_OUTCOME_DELIVERED` only after a 2xx from HA. The ACK
  does not clear the active occurrence; STOP/snooze stay available while the
  window is open.
- Transient errors (network, timeout, 5xx, 429, 408) hand the event back with
  `ReleaseEvent` and a delay of `2^attempts` seconds, at most 300 s, so a short
  HA failure delays an alarm by seconds. If the release fails too, the event
  comes back when the lease expires.
- Structural HA 4xx (400/404/405/409/422) give `ACK_OUTCOME_FAILED` with a
  short detail; retrying will not help until config changes.
- The scheduler owns the attempt limit and sends it with every lease
  (`max_attempts`). On the last attempt a transient error, 401/403 included,
  is acked `ACK_OUTCOME_FAILED` with the HA error, so history shows the cause.
- The local receipt ledger (`BRIDGE_LEDGER_PATH`) reduces duplicates: a
  redelivered event already in the ledger is acked without calling HA. The same
  file atomically stores `activeAlarm`. Writes are atomic (`temp` + `fsync` +
  `rename`). This is **not** exactly-once: a crash between the HA side effect
  and the ledger write, or between ledger and ACK, repeats. The ledger is not a
  source of truth; it keeps event ids and metadata for 30 days, up to 20,000
  entries. Without the file the marker lives only in memory.
- One consumer per queue; the bridge does not coordinate with other instances.
- STOP/FIRE order is guaranteed only within one batch and one source; across
  batches there can be a race, which is why `BRIDGE_POLL_INTERVAL` matters for
  an interactive STOP. A STOP for an alarm not yet started is skipped and does
  not silence a later FIRE.
- One global audio channel: one active alarm is tracked. A second alarm
  overwrites the marker, and the first one's STOP is then safely skipped. After
  a crash between the HA call and the ledger write the marker may be missing;
  that STOP is skipped and the sound has to be stopped in HA by hand.

### Configuration

Required: `HA_URL` (no credentials or query), `SCHEDULER_ENDPOINT` (a
`/home.v1.SchedulerService` suffix is allowed),
`SCHEDULER_SERVICE_TOKEN[_FILE]` (no fallback), `HA_TOKEN[_FILE]` (in execute
mode), `BRIDGE_CONSUMER_ID` (`[A-Za-z0-9._-]{1,64}`). A `_FILE` wins over the
inline value; token values are never logged. `BRIDGE_EXECUTE=true` enables
lease/execute/ack; the default is a dry run that only calls `GetStatus` and,
with a token, `GET /api/`. Optional: `BRIDGE_LEDGER_PATH`, `HA_CA_FILE`,
`SCHEDULER_CA_FILE`, script names, batch size, timeouts: names and
defaults are in `crates/ha-bridge/src/config.rs`.

`BRIDGE_LEASE_SECONDS` (default 300) is checked at start: it must exceed
`batch_size × (HA timeout + scheduler timeout + 1s) + 15s`, otherwise the
bridge exits before leasing.

TLS verification is always on. URLs with `user:pass@` are rejected and
redirects are off (`redirect::Policy::none()`), so the bearer never goes to
another host and a 3xx is an error.

`SIGINT`/`SIGTERM` stop leasing. The event being handled finishes; the rest of
the batch is released without using up an attempt.

### Health

`-healthcheck` asks the scheduler for an authenticated `GetStatus` and is the
readiness check. `-healthcheck -local` only checks that the worker loop of this
pod is alive and is the liveness check, so a scheduler outage does not restart
executors. The worker touches `/tmp/<binary>.heartbeat` on every loop and while
a handler runs; `ha-bridge` has no port, so it is a file. `ha-control` reports
the same heartbeat as `503` on `/healthz`. If the worker task ends without a stop
signal, the process exits with an error.

## ha-control: device and scenario catalog for the phone

```text
phone ── GET  /v1/catalog ─────────────► ha-control ── /api/states, /api/template ─► HA   (read only)
phone ── EnqueueTask(queue=control) ───► scheduler ◄── ListDueEvents ──── ha-control (execute)
                                                       └─ POST /api/services/<domain>/<service> ─► HA
```

### The catalog is discovered from HA

There is no entity list on the server. On each request (cache
`CONTROL_CACHE_TTL`, 3 s) `ha-control` reads from HA: entities of domains
`light`, `switch`, `button`, `scene`, `script` with name, icon and state
(`/api/states`); the HA area (`area_name()` via `/api/template`); hidden
entities (`is_hidden_entity()`, left out); labels (`label_entities()`); the
device (`device_id()` and `device_attr(..., 'name_by_user')` or `name`); and
the entity category from the WebSocket entity registry. New devices, renames,
room moves, hiding and labels are picked up without server or app changes.

Rules, not lists:

| What | Rule |
| --- | --- |
| `light`, `switch` | all, except hidden in HA and `CONTROL_EXCLUDE` matches |
| `button` | kind `button`, one action `press`; for one-off commands (lock/unlock the PC) |
| `switch` with the profile label | kind `profile`: the assistant profile selector, always first |
| `scene` | all (a scene is a user preset by definition); hidden/exclude apply; `unknown` (never activated) still counts as available |
| `script` | **only with the scenario role label**: HA label id `scenario` (`CONTROL_SCENARIO_LABEL`) |
| `speak` action | synthetic entry `action.station_speak` (`kind: "action"`), present only while HA has the script from `HA_SPEAK_SCRIPT`; device and room from the `assist_satellite` entity |
| icon, area, name | display only; never decide what is shown |
| `CONTROL_EXCLUDE=glob,glob` | entity id masks, e.g. `switch.*_child_lock` |
| `CONTROL_TOGGLES` | JSON array of synthetic binary items: `state` (an on/off sensor), `on`/`off` (buttons or switches), optional `onWhen` (the `state` value in which the item is on, default `off`), optional `visibleWhen: {entry, state}` |

`CONTROL_TOGGLES` replaces a pair of buttons with one `switch` entry with
`turn_on`/`turn_off`. For example `toggle.komp_lock` follows
`binary_sensor.komp_razblokirovan` (on = unlocked, so the lock tile is on when
it is `off`) and presses `button.komp_lock`/`button.komp_unlock`; the original
buttons disappear from the catalog. `toggle.komp_light` wraps the single
`switch.komp_light` with `onWhen: "on"`: a plain switch without a registry device
would land in no room and, with the PC off, in the unavailable section.
`visibleWhen` makes the client hide the
item until the named entry is in the given state.

The client groups buttons and other entities without a registry device
(template entities) by shared entity id prefix: `switch.komp` is the base,
`button.komp_lock`/`button.komp_unlock` go into the same device's settings.
This needs the same room and a base entity with the exact local id (`komp`).

**Why a label for scenarios.** HA scripts mix user scenarios with
infrastructure (alarms, RPC wrappers, music actions), and a script has no
native "this is mine" flag: Expose to Assist is a voice concept (music actions
are already exposed), icon and category are decoration, `fields`/`mode` are
technical. Only an explicit label states the user's intent. Labels are native
for any registry entity, scripts included; set them in the UI (Settings,
Areas, labels and zones, Labels, create **Scenario**, then assign it in the
script's settings) or through the entity registry API. YAML cannot set a
label. The `scenario` label means "a scenario I run myself"; it is a domain
role, not a client name, so the app, voice or MCP can share it.

**The `voice_profile` label** marks a `switch` that selects a named assistant
profile. The catalog returns it as `kind: "profile"`, not a device: the app
pins it above scenarios, leaves it out of device filters and counters and draws
a segmented control. State stays a plain HA switch: **`on` is the second
(work) profile, `off` the default (personal)**, with the same
`turn_on`/`turn_off`. The HA entity (e.g. a template switch over an
`input_select`) is the source of truth. Another id can be set with
`CONTROL_PROFILE_LABEL`; without the label it stays a normal device.

### Devices, titles and setting entities

Entries stay flat (one HA entity per entry) but carry `device_id` and
`device`, so the client groups by device. HA's `friendly_name` is
`<device name> <entity name>`; the catalog title drops the device prefix,
leading separators (`*`, `-`, `:` …) and extra spaces. If nothing is left, the
title is the device name; an entity without a device or prefix keeps its name.

`role` separates main entities from device settings:

- `setting`: HA `entity_category` `config` or `diagnostic` (e.g. the speaker's
  `Clock`/`Wake`/`Microphone` switches);
- `setting` also for an uncategorised `switch` when the same device has a
  `light` entity **and** the integration marks no `config`/`diagnostic`
  category on that device. For Yeelight the lamp is the control and
  `delay-off`/`pomodoro`/`save-state`/`*_enable` are its settings, though HA
  reports `null`. Where the integration does mark categories (the speaker),
  the registry is authoritative: the speaker has a `Ring` light, yet
  `Microphones` and `Clock display` with `null` stay primary;
- `primary`: everything else;
- empty: the registry could not be read; the role is unknown and nothing is
  dropped.

Setting entities stay in the catalog; the client decides whether to show them
as a separate group.

The category is read best effort over WebSocket: `/api/states` lacks it and
the entity registry has no REST endpoint. `home-ha` opens one short
`ws(s)://…/api/websocket` connection per catalog refresh, authenticates with
the same token and asks `config/entity_registry/list` (`wss` and `HA_CA_FILE`
for `https`), bounded by the client timeout. On error the catalog has no roles
(and no device heuristic), a warning is logged and the next TTL retries.

Failures: if HA is unreachable, the last known catalog is served with
`statesOk=false` and every entry `available=false`; with no catalog yet,
`502`. If a label or the hidden flags cannot be read, the last complete catalog
is served the same way; without one, the entries that could be read are served
with `statesOk=false` and scripts stay hidden (**fail closed**). Rooms, device
names and roles are best effort. Both executors treat `statesOk=false` as "try
again", not as "unknown entry". Parallel requests share one discovery, and its
HA calls run at the same time.

### The speak action

`action.station_speak` is the only `kind: "action"` entry today. Task:
`{"entry":"action.station_speak","action":"speak","text":"..."}`. The text is
required, trimmed, 1 to 500 chars, no control chars; otherwise
`ACK_OUTCOME_FAILED` with a detail that omits the text. The executor calls
`script.turn_on` for `HA_SPEAK_SCRIPT` with `variables: {message: <text>}`.
The text is user data: it never reaches logs, detail, ledger or reports.
Volume is not passed yet; unknown payload fields are ignored.

### Speaker volume

Two synthetic `kind: "volume"` entries control the Pulsar speaker. Their
entities come from `HA_VOLUME_ENTITY` (a `media_player`) and
`HA_ANNOUNCE_VOLUME_ENTITY` (a `number`), so a payload cannot choose another
entity or service. An unset variable leaves the entry out.

| Entry | `state` | Actions | HA call |
| --- | --- | --- | --- |
| `volume.station` | level 0 to 100 (`round(volume_level*100)`) | `set`, `mute`, `unmute` | `media_player.volume_set`, `media_player.volume_mute` |
| `volume.station_announce` | announcement level 0 to 100 | `set` | `number.set_value` |

`set` needs `level` 0 to 100 in steps of 5, otherwise `ACK_OUTCOME_FAILED`
without an HA call. The entry carries `{"level": 45, "muted": false}`, and
`detailKey` is `catalog.volume.muted` when muted. Both attach to the speaker
device. A missing entity drops the entry; `unavailable` keeps it with
`available: false`.

### Light settings

Capabilities come from HA attributes (`supported_color_modes`,
`min/max_color_temp_kelvin`, `brightness`, `color_temp_kelvin`, `hs_color`,
`effect_list`). The catalog returns `light` only for adjustable lamps:
`brightness`, `colorTemp` (+ Kelvin range), `color`, `effects` and current
values. A lamp without colour gets only temperature; an on/off lamp nothing.

`set` payload: `{"entry","action":"set","brightness":1-100,"kelvin":N,
"hue":0-360,"saturation":0-100,"effect":"Day","transition":0.5}`. `turn_on`
takes the same optional fields, `turn_off` only `transition` (0 to 300 s).
`effect` must be one of `light.effects`; if the lamp reports no `effect_list`
a non-empty string passes through. The executor checks the command against the
lamp's current capabilities (temperature in range, colour only as hue +
saturation, not both temperature and colour, no adjustments on `turn_off`) and
calls `light.turn_on`/`light.turn_off`.

### Execution goes through the scheduler

The phone sends `EnqueueTask(task_type="home.control", queue="control",
payload={"entry": "<id>", "action": "run|turn_on|turn_off|set|speak|press"})`.
The executor rediscovers the catalog and accepts the command only if `entry`
is in it **now**: an id outside the rules (e.g. `script.alarm_stop`) gets
`ACK_OUTCOME_FAILED` without an HA call. `run` is `<domain>.turn_on` for
script/scene; `turn_on`/`turn_off` for light, switch and profile; `speak` only
for `action.station_speak`. Service and entity never come from the payload.
There is deliberately no `toggle`: at-least-once delivery must not flip twice.
If HA is down at execution time the event is released and tried again shortly.
The scheduler knows nothing about the catalog; it only holds queue `control`
(`home` and `tasks` are forbidden to this executor).

A command is only useful while the user still expects it:

- it expires 120 s after it was queued (`ACK_OUTCOME_SKIPPED`);
- it is skipped when a newer command for the same entry has already been
  handled; spoken phrases are exempt, each one is separate;
- scripts and buttons are not repeated after a failure that may have reached
  HA (timeout, 500): the event ends `ACK_OUTCOME_FAILED`.

The phone sees only "queued" (the app rereads device state after about 1.5 s).
There is no dedupe ledger, so a crash between the HA call and the ack can repeat
a `turn_on` or a scenario.

### API

`GET /v1/catalog` with an app token that has module `home` (AccessClient; an
empty token authorises nobody). The response is `{"statesOk": bool,
"entries": [...]}`; `kind` is `scenario`, `light`, `switch`, `profile`,
`action` or `volume`. Order: profile, scenarios, actions, devices by room.
`device_id`, `device`, `role` and `light.effects` are additive and omitted
when empty. Device-level actions come as separate `kind: "action"` entries
with the same `device_id` and their own command, without changing the
`{"entry", "action"}` task format; an old client shows an unknown kind and
cannot act on it. The server only reads. It listens on `CONTROL_LISTEN`
(default `127.0.0.1:8099`); no TLS in process, like the scheduler (trusted
LAN/VPN). Requests time out after 30 s; title and room are cut by chars, not
bytes.

Config mirrors ha-bridge (`HA_*`, `SCHEDULER_*`) plus `CONTROL_CONSUMER_ID`
(required), `HA_SPEAK_SCRIPT`, `HA_VOLUME_ENTITY`, `HA_ANNOUNCE_VOLUME_ENTITY`,
`CONTROL_EXECUTE` (default `false`: catalog only),
`CONTROL_QUEUE` (`control`), the labels, `CONTROL_EXCLUDE`, `CONTROL_TOGGLES`,
`CONTROL_PLAYER_ENTITY` and `CONTROL_MOTION_ADDRESS`.

### Station player

The app's Music tab reads and controls one `media_player` (Music Assistant in
HA) set by `CONTROL_PLAYER_ENTITY`. Every route needs module `home`.

| Route | Does |
|---|---|
| `GET /v1/player` | `state`, `title`, `artist`, `album`, `source`, `durationMs`, `positionMs` at `positionAt`, `serverTime`, `volume` 0 to 100, `muted`, `actions` from `supported_features`, `artwork` (an `entity_picture` hash for cache busting); `configured=false` without the entity |
| `POST /v1/player/command` | `{"action": play \| pause \| play_pause \| next \| previous \| seek \| volume \| mute}` with `positionMs`/`level`/`muted` as needed; `200 {"ok":true}` |
| `GET /v1/player/motion` | the station's music feature stream (`CONTROL_MOTION_ADDRESS`, Pulsar `host:8929`), relayed byte for byte; only a numeric `bands=N` from the query reaches the station (spectrum, version 2); format `pulsar-motion` in the Pulsar architecture doc; no address 404, station down 502 |
| `GET /v1/player/artwork` | `entity_picture` bytes from HA (only `/api/...` paths, only `image/*`, up to 4 MB) |

Player commands go to HA synchronously, not through queue `control`: seeking
and volume sliders are interactive, and lease delays and retries after a
timeout would hurt. An HA error is `502` and the app shows it at once.

## ha-scenario: scenario executor

Leases queue `scenario` with its own `SCENARIO_CONSUMER_ID` and its own
ledger, so `ha-bridge` (`home`) and `ha-control` (`control`) are unaffected.
Definitions live in the scheduler (`ScenarioService`); the executor never
creates or changes them.

```text
scheduler (SQLite durable outbox, queue="scenario")
  │  ListDueEvents(consumer_id=<SCENARIO_CONSUMER_ID>, queue="scenario")
  │  ScenarioService/GetScenario(id)
  ▼
ha-scenario ── /api/states (conditions) ──────────────► HA
             ── catalog discovery + /api/services/... ► HA (steps)
  │
  └─ AckEvent(DELIVERED | SKIPPED | FAILED)
```

Events: `scenario.fire` with `{"scenario_id":"…","trigger_index":0}` (time
trigger) or `{"scenario_id":"…","trigger":"manual"}` (`RunScenario`);
`scenario.stop` (action `STOP`) cancels a running instance of the same
scenario and interrupts `delay` at once. A scenario never runs twice in
parallel: a second FIRE gets `ACK_OUTCOME_SKIPPED` "already running". FIRE runs
in its own task and acks itself, so a STOP from the next lease does not wait
for `delay`.

1. `GetScenario`; missing → `ACK_OUTCOME_SKIPPED` "scenario not found". A time
   trigger on a disabled scenario → SKIPPED "scenario is disabled"; a manual
   run of a disabled scenario is allowed.
2. Conditions: `entity_state` compares `/api/states` exactly; `time_window`
   uses the first time trigger's timezone, otherwise `SCENARIO_TIMEZONE` (required),
   supports windows across midnight and `weekdays` (ISO; for
   a window across midnight the day is the one the window started on). Not met
   → SKIPPED "condition not met".
3. Steps in order: `catalog` resolves entry/action/`params_json` against the
   **live** catalog (same discovery as `ha-control`) and calls the service. HA
   answers 200 for an `unavailable` entity, so an entry that is missing from the
   catalog or has `available: false` there is a failed step without a call. The
   catalog is read again after each `delay`, for devices that an earlier step
   powered on; if that read fails, the last snapshot stays;
   `speak` uses the `action.station_speak` path and never logs the text;
   `delay` is a cancellable `tokio::sleep`.
4. `continue_on_error=false` stops at the first error; `true` logs and
   continues. All steps OK → DELIVERED; any error → FAILED with detail
   `step N: <short reason>` (no speak text). Once steps start there is no
   retry, so a light that comes back later does not switch by surprise.

Retries (the event is released) happen only before the first step: scheduler,
HA, catalog or conditions unavailable, up to the scheduler's attempt limit.

`SCENARIO_LEDGER_PATH` stores `started`/`completed` per `event_id` (JSON v1,
atomic writes, 30 days / 20,000 entries, no step parameters or text).
`started` is written right before the first step. A redelivery with `started`
but no `completed` (crash during `delay`) is FAILED "interrupted" and steps do
not repeat; `completed` is SKIPPED "already completed". Without the path the
ledger is in memory only.

`SCENARIO_LEASE_SECONDS` defaults to 3600: a run longer than the lease cannot
ack (an ack after expiry is rejected), so keep the sum of `delay` steps inside
it. Health checks work as in `ha-bridge`.

## Tests

```bash
cargo test -p ha-bridge
cargo clippy -p ha-bridge --all-targets -- -D warnings
bazel test //solutions/ha-bridge/...
```

The tests never touch a live scheduler, HA or device; fakes run on loopback.
`ha-scenario` coverage includes conditions (midnight windows, weekdays), steps
(catalog OK, unknown and unavailable entry, speak without text leaks, delay cancelled by
STOP), `continue_on_error`, "already running", `interrupted` via the ledger,
disabled + time → SKIPPED and manual for disabled. The process E2E with real
binaries, a fake HA, temp SQLite and ledger is
`projects/home/e2e/scheduler_smoke.py`; it does not check live sound.
