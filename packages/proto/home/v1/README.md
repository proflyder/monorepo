# home.v1 protobuf

- `scheduler.proto`: `SchedulerService` (schedules, timers,
  `ListDueEvents`/`AckEvent`/`ReleaseEvent`, `EnqueueTask`/`CancelTask`, `GetStatus`).
- `scenario.proto`: `ScenarioService`, scenario definitions and `RunScenario`
  into the `scenario` queue. `ha-scenario` executes them, not the scheduler.
- `alarms.proto`: legacy `AlarmService`, a wire-compatible facade over
  schedules (`SCHEDULE_KIND_ALARM`), not a second scheduler.
- `intercom.proto`: `IntercomService`, WebRTC call signalling
  (`solutions/intercom`); carries no media.
- `text.proto`: `LocalizedText` (`key` + `args`), server text as a stable key
  that the client translates with its own resources.

This is an external contract: field names, numbers and enum values are frozen,
changes are additive only. Transport and semantics:
[`docs/GRPC.md`](../../../../docs/GRPC.md).

## Error localisation

A Connect error carries `message` and a `home.v1.LocalizedText` detail. Android
translates the key through `strings.xml`, then falls back to `message`, then to
a generic text. The server never puts a human-readable phrase in `key`.

## Generated types

Only the Rust stubs are committed (`packages/rust/home-proto/src/generated`,
regenerate with `generate.sh`). Android uses kotlinx.serialization DTOs
(`projects/mobile/android/core/network/impl/src/main/kotlin/dev/proflyder/home/core/network/WireDtos.kt`).
The `proto_library` in `BUILD.bazel` is the schema for descriptor tooling.

## Contract notes

- `ListSchedules` with `SCHEDULE_KIND_UNSPECIFIED` does not return
  `SCHEDULE_KIND_SCENARIO` or `SCHEDULE_KIND_TASK` rows; they appear only when
  that kind is requested, so older clients never list a kind they do not know.
- `task_type` and `queue` on a schedule are valid only for `SCHEDULE_KIND_TASK`.
- `RunScenario` works on a disabled scenario too: `enabled` only gates the
  automatic time triggers.
- `GetStatus.ready` is true only after a recent successful tick; a stale
  `last_tick_unix` does not hide a failing tick.
- Intercom SDP bodies pass through unchanged and are never logged. An empty
  `GetIceConfig` list means host candidates only (LAN/VPN).
