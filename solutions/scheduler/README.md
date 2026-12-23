# scheduler

Durable scheduler for alarms, reminders, timers and generic tasks. One
process, one SQLite database, one tick thread. It **never plays sound**: it
records an occurrence in a durable outbox, and an executor (HA bridge,
Android, a future agent) leases the event, acts and acknowledges it.

Rust crate `crates/scheduler`; home deployment:
[`projects/home/kubernetes/scheduler/`](../../projects/home/kubernetes/scheduler/README.md).
`testdata/contract`, `testdata/planner`, `testdata/ids.json` and
`testdata/go_v1.sql` (v1 schema dump) are frozen golden data.

## Contract

`packages/proto/home/v1/scheduler.proto` (`SchedulerService`: schedules,
timers, outbox, generic queue, status) and `scenario.proto`
(`ScenarioService`). `home.v1.AlarmService` is served on the same listener by
the same implementation: a facade over the same schedules, not a second
scheduler. All 8 of its RPCs run over `kind=SCHEDULE_KIND_ALARM`;
`Alarm.revision` gives optimistic concurrency for `UpdateAlarm`, and
`last_ring_unix` means "last emission", not "was heard".

Streaming (`WatchEvents`) is deferred; unary is enough for the phone and the
HA bridge. Connect JSON uses lowerCamelCase field names, `int64` as decimal
strings, and may omit empty or default fields.

One listener serves Connect unary (JSON and binary) and gRPC-Web over
HTTP/1.1. There is no separate REST API: `Content-Type: application/json` +
`/home.v1.SchedulerService/<Method>` is Connect JSON. gRPC over h2c is not
served: `connectrpc` is built only with feature `json` (no `hyper/http2`);
adding h2c is a separate decision with an image dependency review.

Auth: `Authorization: Bearer <token>` on every RPC, constant-time compare over
SHA-256, never logged. `SCHEDULER_CONSUMERS` optionally restricts
`consumer_id` to an allowlist.

## Recurrence, UTC and the Time-Zone header

The server stores and computes **only UTC**: `at_*` is a UTC time of day,
`weekdays` a UTC ISO mask (1=Mon..7=Sun), `once_unix` a UTC instant. Neither
protobuf nor the DB has a `timezone` field.

The client must send `Time-Zone: <IANA>` on **every** request
(`SchedulerService` and `AlarmService`). The API converts
`at`/`once_date`/`weekdays` from the client zone to UTC on write and back on
read; `nextDueUnix`/`nextRunUnix` are UTC epochs the client renders. Without
the header times are treated as UTC with a warning; an unknown zone gives
`400 invalid Time-Zone header`. The conversion lives in one place,
`api/zone.rs` + `domain/rule.rs` (`local_to_utc`/`utc_to_local`), including
shifting the day mask across UTC midnight. Example: "weekdays 03:00" in a
UTC+5 zone is stored as Sun-Thu 22:00 UTC and shown to a UTC+3 client as
Mon-Fri 01:00.

`REPEAT_KIND_ONCE/DAILY/WEEKDAYS/WEEKENDS/CUSTOM`. A reminder is
`SCHEDULE_KIND_REMINDER` and must be `REPEAT_KIND_ONCE` with `once_date`.
Recurring next-fire is a calendar calculation in UTC without tzdb or DST; DST
transitions are the client's problem.

## Late and missed occurrences

- Grace is `SCHEDULER_MISSED_GRACE_SECONDS` (default 600); an occurrence within
  grace is emitted as `FIRE`.
- An older occurrence becomes an explicit `SKIPPED` event with
  `detail=missed_grace`, and the schedule **coalesces** to the first
  occurrence after `now`. Missed days never turn into a flood of events and
  never block timers.
- A timer overdue by any amount is emitted once (the countdown ended while the
  process was down).
- `ONCE` is disabled after emission; snooze still works while the ringing
  window is active.

## Ringing window, stop and snooze

The active occurrence is stored on the schedule (`active_occurrence_unix`,
`active_until_unix`) **apart from** the event's transport state
(`PENDING/LEASED/DELIVERED`). So:

- a `DELIVERED` ack means "the executor accepted the action" and does not
  remove `Stop`/`Snooze`;
- `SnoozeSchedule` queues an immediate `STOP` control event and a delayed
  `FIRE` (same occurrence, `snooze_seq+1`);
- `StopSchedule` queues an immediate `STOP` and cancels pending triggers;
- `SkipScheduleOccurrence` moves a recurring schedule to the next occurrence
  without disabling it; a ring that has already started is not touched (use
  `StopSchedule`). One-shot and disabled schedules are rejected;
- `CancelTimer` on a fired timer cancels its undelivered `FIRE`;
- a second `Stop` in the same window is idempotent (same STOP event);
- `Snooze` after `Stop` is `FAILED_PRECONDITION`;
- snoozing again during a snooze wait is allowed;
- `UpdateSchedule` and `SetScheduleEnabled(true)` during an active occurrence
  (ringing or pending snooze) close it with a durable STOP
  (`detail=rule_changed`) carrying the old label/payload and cancel that
  occurrence's pending `FIRE`; a `Stop` right after the edit is idempotent;
- `SetScheduleEnabled(false)` cancels a pending snooze and closes its
  occurrence. While the alarm is ringing it does not close the window: STOP
  comes when `RingWindow` ends;
- snooze and stop never shift the recurrence.

`DueEvent.action`: `FIRE` starts an occurrence, `STOP` stops the sound.
Control events **never overwrite** the user's `payload_json`; the reason is in
`detail`. Trigger and control events have different stable dedupe identities.

### Ring window expiry

`RingWindow` (`SCHEDULER_RING_WINDOW_SECONDS`, default 900) is the **maximum
length of one ring**, not a delivery grace. The scheduler owns the occurrence
lifecycle, so expiry closes the ring, not just the state:

- In the same tick transaction, pending/leased `FIRE` events of **that**
  occurrence become `SKIPPED` (`detail=ring_window_expired`), so a late
  delivery cannot start the sound after the window closed.
- For `SCHEDULE_KIND_ALARM` exactly one logical STOP is created with the
  expired `occurrence_unix` and the stable dedupe key
  `expiry:stop:<kind>:<id>:<occurrence>`; another tick, a restart or a lease
  redelivery return the same event id. Delivery is the normal at-least-once
  durable queue, retries capped by `SCHEDULER_EVENT_MAX_ATTEMPTS`; HA treats a
  repeated STOP on a silent ring as a no-op.
- The window and snooze clear and the revision grows.
- Reminders and timers get no global STOP (they have no safe shared stop);
  their pending `FIRE` is cancelled too.
- For a scenario the window limits only the start. A `FIRE` nobody has leased is
  skipped; a leased one is left to its executor, so a long run keeps its
  outcome and an expired lease is delivered again.
- `StopSchedule` within `RingWindow` after expiry is idempotent (replays the
  same STOP); `SnoozeSchedule` stays `FAILED_PRECONDITION`.
- The expired occurrence's STOP never touches the next occurrence of the same
  schedule: the bridge matches source + occurrence, HA matches source + FIRE
  event id.

## Scenarios

`ScenarioService` stores scenario definitions. The scheduler is their only
owner; it neither runs steps nor evaluates conditions (`ha-scenario` in
`solutions/ha-bridge` does).

- v1 triggers: `manual` and `time` (IANA timezone, `WallTime`, repeat
  once/daily/weekdays/weekends/custom with the same DST policy as schedules).
  The model is a `oneof`, so new trigger kinds do not break it.
- v1 conditions: `entity_state{entity_id,state}` and
  `time_window{start,end,weekdays}`, evaluated by the executor.
- v1 steps: `catalog{entry_id,action,params_json}` (`home.control` format),
  `speak{text}` (1 to 500 chars, no control chars), `delay{seconds}` (1 to
  3600).
- Limits: label up to 80 bytes, up to 8 triggers, 8 conditions and 32 steps,
  body up to `SCHEDULER_MAX_PAYLOAD_BYTES` (16 KiB).

Time triggers have no queue of their own: on create, update and enable each
time trigger becomes a `schedules` row with `kind=SCHEDULE_KIND_SCENARIO` and
payload `{"scenario_id":"…","trigger_index":n}`, reusing tick, DST, missed
grace, dedupe and the outbox. The event goes to queue `scenario` with
`task_type=scenario.fire`. Update, delete and enable rebuild these rows in the
same transaction as the definition: the active occurrence closes as with
`rule_changed`, a run that is still leased gets a STOP, and pending FIREs are
cancelled. A one-shot trigger that has already passed stays in the definition
and never fires again; only a new or changed one-shot date must be in the future. A disabled scenario keeps its
rows with `enabled=0` and `next_due=0`; deleting the scenario deletes them.
`RunScenario` queues a manual event (`{"scenario_id":…,"trigger":"manual"}`)
on the same queue; a non-empty `idempotency_key` returns the same event.
Manual runs work on disabled scenarios too: `enabled` turns off only automatic
triggers.

`GetStatus.scenario_store_supported=true`; `scenario_execution_supported`
reflects the deployment flag `SCENARIO_EXECUTION` (default `false`).
`ListSchedules` without an explicit `kind` excludes scenario rows, so Android
alarms and voice scripts never see internal triggers. Direct
`Update/Delete/SetScheduleEnabled/Snooze/StopSchedule` on a scenario row
answer `FAILED_PRECONDITION` (`managed by scenario <id>`), and `CreateSchedule`
with `kind=SCENARIO` is `INVALID_ARGUMENT`.

## Durable outbox, leases, tasks

- `events.dedupe_key` is unique; event id = UUIDv5(dedupe identity), so a
  repeated tick, redelivery and restart return the same id.
- `ListDueEvents` leases events (`lease_seconds`, default 60) and bumps
  `attempts`; an expired lease returns to `PENDING`, and after
  `SCHEDULER_EVENT_MAX_ATTEMPTS` the event is `FAILED`. Every leased event
  carries this limit as `max_attempts`, so executors need no limit of their own.
- `ReleaseEvent` gives a leased event back early: it returns to `PENDING` after
  `retry_after_seconds`. `not_started` also gives back the attempt, for events an
  executor leased but never touched.
- The first `AckEvent` needs `LEASED`, the exact `consumer_id` and an unexpired
  lease; an invalid ack does not count as a consumer heartbeat. Terminal
  replays are idempotent.
- `EnqueueTask` is a real durable generic queue: `task_type`, JSON payload (up
  to 16 KiB), `run_at_unix`, `queue`, idempotency key. One-shot;
  see "Recurring generic tasks" for repeats.
- Alarm, reminder and timer events go to queue `home` with
  `task_type=alarm.fire|reminder.fire|timer.fire` (plus `.stop` for control);
  generic tasks default to `tasks`. An executor leases only its own queue;
  `ListDueEvents.queue=""` is admin/all.
- `CancelTask` cancels only a `PENDING` task event; leased is a precondition
  failure.
- `GetStatus` shows the server clock, backlog, known queues, consumer liveness,
  `ready` and the last tick error. It never claims the sound was heard.
- `SCHEDULER_EVENT_RETENTION_SECONDS` purges terminal events, old
  idempotency keys, deleted schedules and finished timers. Revoked app tokens
  stay: the row stops the seed file from bringing the token back.

### Recurring generic tasks

A schedule with `kind=SCHEDULE_KIND_TASK` queues a generic task on every
occurrence. It needs `task_type`; an empty `queue` means `tasks`. It must recur:
`REPEAT_KIND_ONCE` is rejected, because `EnqueueTask` with `run_at_unix` already
covers a single run. The kind cannot change to or from `TASK` on update.

- Each occurrence is a `SOURCE_KIND_TASK` event with the schedule's id as
  `source_id` and follows the lease, ack, retry and `CancelTask` rules above.
  It opens no ringing window, so it waits for its executor for any length of
  time and `Snooze`/`Stop` answer `FAILED_PRECONDITION`. If an executor is away
  for several days, every queued occurrence is waiting when it returns.
- Missed occurrences follow the common policy ("Late and missed occurrences").
  A server down over one occurrence still queues it within grace and records it
  as `SKIPPED` after that. A server down over several records only the oldest as
  `SKIPPED` and continues with the first one after `now`, even if the latest
  missed one is still within grace. A task that must catch up has to compute the
  gap from its own last run.
- Pausing (`SetScheduleEnabled(false)`) and `UpdateSchedule` affect only later
  occurrences; a queued one keeps its old type, queue and payload and can be
  cancelled with `CancelTask`. Resuming never replays the paused time.
- Deleting cancels queued occurrences (`detail=deleted`) and leaves a leased one
  to its executor, which may already be running it.
- `ListSchedules` without a `kind` hides these rows, and their changes send no
  sync push. App tokens other than the owner's get `PERMISSION_DENIED`:
  otherwise `alarms_timers` alone would allow queueing any task.

There is no external broker: a SQLite outbox is enough for one home service.
A broker, if ever needed, becomes another consumer/producer and
`EnqueueTask`/`ListDueEvents`/`AckEvent` stay the contract. The scheduler
imports no assistant or HA code; MCP is the shared `solutions/mcp-gateway`.

## Storage

SQLite through `home-sqlite` (`rusqlite`, bundled), WAL, `busy_timeout`, one
connection and so one writer. A tick inserts the event and advances its source
in one transaction. A second process on the same DB is not supported. The
schema version is checked: a DB newer than the binary is rejected, so rolling
the binary back after a migration needs the previous DB copy. Older databases
migrate in place at start without touching schedules, timers, events or
idempotency. `backup.sh` copies the whole file and needs no schema awareness.

v4 moved the push registry's key from the FCM token to a stable `device_id`.
v3 rows keyed by token keep the token as a provisional `device_id`; the first
registration from an updated app sends the real `device_id` and collapses the
old row instead of creating a second one.

### Push devices (`/v1/push/devices`)

The phone registers its FCM token on the same endpoint and bearer as Connect
RPC: `POST /v1/push/devices` (upsert by the app's stable `deviceId`, up to 16
devices), `POST /v1/push/devices/rename` (kept for old app versions: changes
nothing and returns the device), `POST /v1/push/devices/remove`,
`GET /v1/push/devices` (read by `solutions/phone-push`). This is plain JSON
next to the Connect fallback, so the phone needs no second address or token.
The scheduler stores tokens and sends nothing; the FCM account and sending
live in `phone-push`. A token rotation updates the row of the same
`device_id`; tokens are unique. Responses carry the token (the registry needs
it), but it is never logged or spoken by MCP tools.

The device name is the name of the app token the phone registered with:
registration takes it from the token and ignores `deviceName` in the body, and
reads substitute the active token's current name, so renaming a token shows up
at once. Rows without an active token keep the stored name. The phone reads
its own name from `GET /v1/me`.

### Notification history (`/v1/push/history`)

History is per-device scheduler state. The device comes from the
`Home-Device-Id` header on every request; without it `400
{"error":"device_required"}` (the client knows only this code). `phone-push`
writes rows after a successful delivery, one per delivered `deviceId`.

- `GET /v1/push/history?cursor=&limit=20`: newest first, keyset cursor
  `created_unix:id`, `nextCursor` only on a full page, `limit` at most 50;
- `GET /v1/push/history/unread-count`: `{"unread":n}` for the badge;
- `POST /v1/push/history/read` `{"id","read"}`, `POST .../read-all`
  (`{"updated":n}`), `POST .../remove` `{"id"}`, `POST .../clear`;
- `POST /v1/push/history`: the internal write from `phone-push`; an explicit
  `id` makes a retry idempotent.

`type` is `notify|find`; title up to 120, body 500, deep link 512 chars. At
most 200 rows per phone, oldest evicted. Removing a `push_devices` row
(including the token collapse) deletes its history. Every history change sends
a sync push `entity=notifications` only to the history owner
(`targetDeviceId`), and none when the change came from that same phone, which
already applied it optimistically.

### VPN profiles (`/v1/vpn/*`)

WireGuard access for the app, on the same base URL and bearer as
`/v1/push/devices`. The phone generates the key pair and sends only the public
key; the private key never leaves the phone.

- `POST /v1/vpn/profile` `{"deviceId","publicKey","deviceName"}`: idempotent
  upsert by `deviceId`; the pool address is kept and a key rotation updates the
  same row. Another device's key gives `409`, a bad key or `deviceId` `400`, no
  settings `503`. The response `{"profile":{...}}` has the WireGuard interface
  and peer (server key, `endpoint`, `lanEndpoint`, `allowedIps`,
  `persistentKeepalive`), `splitAllowedIps` and a fallback `ocserv` block.
- `POST /v1/vpn/profile/remove` `{"deviceId"}` returns `{"removed":bool}`.
- `GET /v1/vpn/peers` is for the peer sync on the VPN host, with its own bearer
  `SCHEDULER_VPN_SYNC_TOKEN_FILE`; the tokens are not interchangeable.

Settings are JSON in `SCHEDULER_VPN_SETTINGS_FILE`. Without the file, or with
an invalid one, the service starts and the VPN API answers `503`. The optional
`lanEndpoint` (`host:port` on the home network) is the WireGuard address
inside the home: the router does no hairpin NAT for UDP, so the public
`endpoint` does not answer from the home Wi-Fi. The server never issues ocserv
client certificates: only the owner holds the CA key.

## App access (modules)

The scheduler SQLite is the source of truth: `app_tokens` stores only the
sha256, name, module set and owner flag; `access_meta` holds a monotonic
revision. Tokens are created only through the admin API (the value is shown
once). The old shared token was imported at migration as «Мама» ("Mom", id
`mama`) with every module except `admin` and `secrets`, the owner's choice so
existing phones, HA and APKs kept working. There is one owner token (id
`owner`); it cannot be revoked or lose `admin`. Names are unique
case-insensitively (Cyrillic included); a revoked token's name is freed. At
most 64 active tokens (`429`).

The owner token seed (`SCHEDULER_APP_TOKENS_FILE`) applies on every start: a
new token is inserted with the seed's name; for an existing one the seed
updates only the sha256, modules and owner flag and keeps the stored name, so
a rename in the app survives deploys.

| Module | Endpoints |
|---|---|
| `base` | `SchedulerService/GetStatus`, `GET /v1/me`, `POST /v1/push/devices` |
| `home` | `GET /v1/catalog` (ha-control); `EnqueueTask/CancelTask` only with `queue=control`, `taskType=home.control` |
| `scenarios` | `ScenarioService/*` |
| `alarms_timers` | `AlarmService/*`, `SchedulerService/*` for schedules and timers |
| `intercom_call` | `IntercomService/*` |
| `notifications` | `GET /v1/push/devices`, `/v1/push/devices/{remove,rename}`, `/v1/push/history*`, own token's devices only; admin sees all |
| `chat` | `mcp-gateway /v1/chat/*` (except the service `/v1/chat/alerts`) |
| `vpn` | `POST /v1/vpn/profile`, `/v1/vpn/profile/remove` |
| `system` | `mcp-gateway /v1/system/summary|hosts|k8s|devices` |
| `infra_reports` | reserved, no app endpoints yet |
| `alerts` | filters alert messages in `/v1/chat/messages` and `/v1/chat/events` and alert card pushes; `/v1/chat/alerts` takes the separate Alertmanager token (`chat-alerts`) |
| `secrets` | `secrets-gateway /v1/secrets/*` and step-up; owner only |
| `admin` | `GET /v1/access/modules`, `GET/POST /v1/access/tokens`, `PATCH/DELETE /v1/access/tokens/{id}` |

Every valid token gets `base`; the owner gets everything. A request without
the module gets `403 {"error":"module_forbidden","module":"<id>"}`; a missing
or wrong token `401`. `scenarios` can run any HA action, so it is as strong as
`home`; grant it to the same people.

Admin API errors: unknown module id `400`; taken name or granting `admin`
`409`; granting `secrets` to a non-owner `403 module_forbidden` (store and
API); token limit `429`. `PATCH` applies name and modules in one transaction.
Revoking a token deletes its push devices, their history and its VPN peers.

Push devices and VPN peers are bound to the registering `token_id`:
list/rename/remove/history filter by token, another token's
`Home-Device-Id` gives `404`, owner and service token see all. At start,
ownerless rows from before that binding are assigned to the legacy «Мама»
token, idempotently, so current phones keep refreshing their FCM token without
`409`. Registration is atomic. A device of another token can be re-registered
only with the same FCM token (the same app install, e.g. moving from «Мама» to
a named token) or with the owner token; otherwise `409`. A VPN peer of another
token can be taken over only by the owner: a WireGuard public key is not a
secret and proves nothing. `GET /v1/push/devices?module=<id>` with an unknown
module gives `400`.

The internal `GET /v1/access/snapshot` (service token) returns
`{revision,tokens:[{id,name,sha256,owner,modules}]}`; no header `401`, an app
token `403 service_only`. Consumers (`AccessClient` from `home-app-auth`)
refresh it every 30 s and on demand for an unknown token (at most once a
second, concurrent requests share one refresh). After an hour without a
successful refresh the cache is stale and every app request gets `401` (fail
closed): an hour covers a long rollout or a scheduler move without breaking
calls and control, while a revoke with a live scheduler lands within 30 s.
Unknown modules in a snapshot are ignored with a `warn`. The scheduler
publishes a sync `entity=access`, but Android does not handle it yet, so the
phone sees module changes on its next `/v1/me` read. The service token lives in
the same secret; the scheduler refuses to start if the service token (or
`service_token_previous`) equals the legacy app token. Rotation:
`admin:app-token-bootstrap --rotate-service` (`docs/OPERATIONS.md`).

## Configuration

`SCHEDULER_*`, with legacy fallbacks `ALARM_DB_PATH` and `ALARM_LISTEN`:

```text
SCHEDULER_DB_PATH=scheduler.db
SCHEDULER_LISTEN=127.0.0.1:8098
SCHEDULER_TOKEN=...                         (or SCHEDULER_TOKEN_FILE; the legacy app token)
SCHEDULER_APP_TOKENS_FILE=...               (optional owner token seed from OpenBao)
SCHEDULER_SERVICE_TOKEN_FILE=...            (required, no fallback)
SCHEDULER_SERVICE_TOKEN_PREVIOUS_FILE=...   (optional, second service token during rotation)
SCHEDULER_MISSED_GRACE_SECONDS=600
SCHEDULER_RING_WINDOW_SECONDS=900
SCHEDULER_EVENT_RETENTION_SECONDS=2592000
SCHEDULER_MAX_TIMERS=64
SCHEDULER_MAX_TIMER_SECONDS=604800
SCHEDULER_MAX_PAYLOAD_BYTES=16384
SCHEDULER_EVENT_MAX_ATTEMPTS=10
SCHEDULER_TICK_MS=1000
SCHEDULER_CONSUMERS=ha-bridge,android       (optional allowlist)
SCENARIO_EXECUTION=false
SCHEDULER_VPN_SETTINGS_FILE=...             (optional; without it /v1/vpn/* answers 503)
SCHEDULER_VPN_SYNC_TOKEN_FILE=...           (optional, bearer for /v1/vpn/peers)
SCHEDULER_PUSH_URL=http://phone-push:8095   (optional, sync pushes)
```

Sync pushes: with `SCHEDULER_PUSH_URL` set, after each mutation of an alarm,
reminder, timer or scenario (RPC or engine tick) the scheduler sends
`POST {url}/v1/push/sync` `{entity, op, id, originDeviceId}` in the background
with the service token. `entity` is `alarms|reminders|timers|scenarios` (by
schedule `kind`), `notifications` (history change) or `access` (token change);
`op` is `upsert|delete`. Optional `targetDeviceId` addresses one device (for
history); `originDeviceId` comes from the request's `Home-Device-Id` and that
device gets no push. Delivery errors are only logged and never affect the RPC.

The token is required; `SCHEDULER_TOKEN_FILE` wins over `SCHEDULER_TOKEN`. The
timezone is never read from env; it comes in the `Time-Zone` header.
`-healthcheck` and `-status` read the token from the file and never put it in
argv. IANA tzdata is built into the binary for minimal hosts.

## Build and checks

```bash
cargo test -p scheduler
cargo clippy -p scheduler --all-targets -- -D warnings
bazel test //solutions/scheduler/... //packages/proto/...
```

`proto_library` in `packages/proto/home/v1` is the canonical schema; the Rust
stubs are regenerated by `packages/rust/home-proto/generate.sh`.

## Limits

- `ha-scenario` runs queue `scenario`; scenario event triggers beyond manual
  and time are not supported.
- No streaming `WatchEvents`.
- SQLite is for one process; scaling out needs another storage or broker.
- Sound, volume, ringtone and source restore stay in HA/Pulsar.
