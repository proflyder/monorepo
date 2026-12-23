# gRPC/Connect contract

The `home.v1` contract that Android, the HA executors and voice use to talk to
the scheduler and intercom. Why this stack: `DECISIONS.md` 41, 48a. The RPC
lists are in the `.proto` files; this page holds what the schema cannot say.

## Services

```text
packages/proto/home/v1/scheduler.proto   home.v1.SchedulerService (main)
packages/proto/home/v1/scenario.proto    home.v1.ScenarioService
packages/proto/home/v1/alarms.proto      home.v1.AlarmService (legacy facade)
packages/proto/home/v1/intercom.proto    home.v1.IntercomService (WebRTC signalling)
```

- `SchedulerService` is one contract for schedules, timers, the durable outbox
  and the generic task queue.
- `ScenarioService` runs in the same scheduler process; the scheduler stores
  definitions, `ha-scenario` executes them.
- `AlarmService` is a wire-compatible facade over the same schedules
  (`SCHEDULE_KIND_ALARM`), same process and database, not a second scheduler.
  `Alarm.revision` (field 12) was added for optimistic concurrency.
- `IntercomService` lives in `solutions/intercom`, not in the scheduler. It
  stores no media and writes nothing to disk.

## Transport

One listener (`SCHEDULER_LISTEN`, default `127.0.0.1:8098`) serves through the
official Rust `connectrpc` (feature `json`, to keep HTTP/2 out of the station
firmware):

- Connect unary, JSON (`application/json`) and binary (`application/proto`);
- gRPC-Web for browser clients behind a proxy (HTTP/1.1);
- gRPC over h2c is not served: no live client uses it (Android, HA, bridge and
  healthcheck use Connect JSON). It can come back as a separate `h2` dependency
  without a contract change.

There is no REST facade: `POST /home.v1.SchedulerService/CreateSchedule` with a
JSON body is Connect JSON over the same protobuf. TLS and external proxying
belong to the deployment layer; there is no built-in TLS.

Protobuf JSON rules:

- field names are lowerCamelCase (`nextDueUnix`, `consumerId`);
- `int64` is a decimal string, `int32` a number;
- enums are string names (`SCHEDULE_KIND_ALARM`, `REPEAT_KIND_DAILY`);
- default-valued fields may be absent from responses;
- every `SchedulerService` and `AlarmService` request carries
  `Time-Zone: <IANA>`, the zone in which the client sends and reads `at`,
  `onceDate` and `weekdays`. The server stores UTC and converts in one place.
  Without the header times are UTC (with a log warning); an unknown zone gives
  `400 invalid Time-Zone header`. There is no `timezone` field in the body or
  the database.

## Auth and limits

- `Authorization: Bearer <token>` on every RPC; constant-time comparison of
  SHA-256.
- App tokens are checked per module (`base` for GetStatus, `alarms_timers`,
  `scenarios`, `home` for EnqueueTask/CancelTask). The service token comes from
  `SCHEDULER_SERVICE_TOKEN[_FILE]`, is mandatory, and never falls back to
  `SCHEDULER_TOKEN`; without it the process does not start.
- `SCHEDULER_CONSUMERS` is an optional `consumer_id` allowlist for executors.
- Request/message body is limited to 1 MiB, the schedule payload to 16 KiB
  (`SCHEDULER_MAX_PAYLOAD_BYTES`).
- Token values and payloads are never logged; `GetStatus.last_tick_error` is
  bounded and carries no secrets.

### Intercom server streaming

`IntercomService/Watch` is the only streaming RPC: one long-lived server stream
per endpoint, while unary `SendSignal` carries SDP/ICE the other way. Connect
server streaming works over HTTP/1.1 and suits Android; Connect bidi would need
HTTP/2 and is not used.

Intercom auth accepts an app token whose modules include `intercom_call`, checked
against the scheduler's access snapshot, and the station device token. The
identity (`phone`/`station`) comes from the matching token; `endpoint_id` in
`WatchRequest` must equal it. A non-participant gets `PERMISSION_DENIED`. SDP
bodies are never logged.

## Semantics clients must know

- Time: a rule is stored in UTC and converted from and to the request's
  `Time-Zone`. A recurring schedule keeps its UTC time over a DST change, so its
  local time moves by the offset. `next_due_unix` is UTC epoch seconds.
- Missed grace: 600 s by default. An older occurrence emits an explicit
  `SKIPPED` event, then the schedule jumps to the next occurrence after `now`
  (coalescing, no avalanche).
- Ringing window: the active occurrence is stored on the schedule
  (`active_occurrence_unix`, `active_until_unix`), separate from the event's
  transport state. A `DELIVERED` ack does not block `Stop`/`Snooze`.
  `RingWindow` is the maximum ring duration: the tick closes an expired window
  and, in the same transaction, enqueues a durable `STOP` for that occurrence
  (alarm) and cancels a pending `FIRE` of the same occurrence. The executor must
  accept that STOP idempotently and leave newer occurrences alone. Editing or
  re-enabling a rule during an active occurrence closes it with the same durable
  STOP (`detail=rule_changed`).
- Control events: `SnoozeSchedule` enqueues an immediate `STOP` plus a delayed
  `FIRE`; `StopSchedule` an immediate `STOP`. `DueEvent.action` is
  `FIRE`/`STOP`; `UNSPECIFIED` from old rows means `FIRE`. Control events never
  change the user's `payload_json`; the reason is in `detail`.
- Recurrence: snooze/stop do not shift the schedule. `ONCE` turns off after
  emission but can be snoozed inside the active window.
- Idempotency: `CreateSchedule`, `StartTimer` and `EnqueueTask` take a key; a
  repeat with the same payload returns the original resource, another payload
  gives `ALREADY_EXISTS`.
- Revision: a non-zero `UpdateSchedule.expected_revision` that does not match
  gives `ABORTED`. Engine changes (fire, snooze, stop, window expiry) bump the
  revision, so a stale UI cannot overwrite newer state.
- Outbox: `ListDueEvents` leases events (`lease_seconds`); an expired lease
  comes back with the same id; after the attempt limit the event is `FAILED`.
  The first `AckEvent` needs `LEASED`, the exact `consumer_id` and an unexpired
  lease. `ReleaseEvent` has the same conditions and returns the event early;
  a leased event carries the limit as `max_attempts`.
- Queues: alarm/reminder/timer conveniences go to `home` with
  `task_type=alarm.fire|reminder.fire|timer.fire` (`.stop` for control).
  Generic `EnqueueTask` goes to `tasks` (default) or the named queue
  (`home.control` to `control`), and so does each occurrence of a
  `SCHEDULE_KIND_TASK` schedule. An executor leases only its own queue;
  `queue=""` means admin/all. Scenario events are isolated in the `scenario`
  queue (`scenario.fire`/`scenario.stop`), never reach `home`, and only
  `ha-scenario` leases them.
- Sound: the service never claims an alarm sounded. `GetStatus` reports server
  clock, backlog, known queues, consumer liveness, `ready` and the last tick
  error. Only the executor confirms audibility.

## Errors

| Code | When |
|---|---|
| `INVALID_ARGUMENT` | bad timezone/time/date/weekday, payload over 16 KiB, duration out of bounds, bad task_type/queue |
| `NOT_FOUND` | unknown id or deleted resource |
| `ALREADY_EXISTS` | idempotency key with another payload |
| `ABORTED` | revision conflict |
| `FAILED_PRECONDITION` | snooze/stop outside the ringing window, cancel of a leased task, ack without an active lease, wrong consumer |
| `PERMISSION_DENIED` | consumer outside the allowlist, task schedule with a non-owner app token |
| `RESOURCE_EXHAUSTED` | active timer limit reached |
| `UNAUTHENTICATED` | missing or wrong bearer |
| `INTERNAL` | internal error, no details to the client |

## Generated sources

Rust stubs (`connectrpc-build` + `buffa`) are committed in
`packages/rust/home-proto/src/generated`, so `cargo`/`bazel build` need no
protoc. Regenerate with `mise exec -- packages/rust/home-proto/generate.sh`
(protoc from `mise.toml`); `--check` verifies. The script records the hashes
of the proto files, and a `home-proto` test fails when a proto file changes
without regeneration. Android uses typed
kotlinx.serialization DTOs (`WireDtos.kt` in
`projects/mobile/android/core/network/impl`) over Retrofit Connect JSON
clients. `packages/proto/home/v1/BUILD.bazel` keeps the `proto_library` as the
canonical schema for descriptor tooling and other languages.

## Clients

- Android (`projects/mobile/android`) speaks Connect JSON. The server is
  authoritative for schedules and events; there are no native phone alarms.
  Transport is LAN/VPN; TLS terminates at Traefik.
- `ha-bridge` leases only `queue=home` and maps `alarm.fire` to `alarm_start`,
  reminder/timer to the announce script, `STOP` to `alarm_stop`.
- `ha-control` serves `GET /v1/catalog` from live HA (scenarios are scripts
  labelled `scenario`) and executes only `home.control` from the `control`
  queue.
- `ha-scenario` leases the `scenario` queue: conditions
  (`entity_state`/`time_window`) and `catalog`/`speak`/`delay` steps from the
  scheduler definition; STOP cancels a running `delay`.

## Not implemented

- Streaming `WatchEvents` in the scheduler (intercom has its own `Watch`).
- Event-trigger rules for generic tasks: they run once (`EnqueueTask`) or on a
  recurrence (`SCHEDULE_KIND_TASK`).
- Event triggers for scenarios (definitions support only manual and time).
- A `scheduler.*` group in `mcp-gateway`.
- Kafka or another external broker. SQLite inbox/outbox is enough for one
  service; a broker can come later without a contract change.
