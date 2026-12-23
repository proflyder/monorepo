# SRV2. Scheduler and executors

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `develop` at `ec2d00fc`. Short paths: `sched/` = `solutions/scheduler/crates/scheduler/src/`, `bridge/` = `solutions/ha-bridge/crates/ha-bridge/src/`, `k8s/` = `projects/home/kubernetes/scheduler/`.

## SRV2-12. Recurring times are converted with a fixed January offset

- P3, bug, size M
- Where: `sched/domain/rule.rs:456`, `sched/domain/rule.rs:500`, `sched/store/scenario.rs:920`, `solutions/scheduler/README.md:56`
- Problem: Local time is converted through a reference week in January 2026. In a zone with summer time, a daily 07:00 alarm created in July fires at 08:00 from its first day. The README leaves DST to the client, but the client sends local time and a zone, so it cannot correct this. The home zone has no DST, so today this affects only reuse and travel.
- Fix: Store local time with the zone and compute each run with tzdb; use literal expected timestamps in the test. If DST stays unsupported, reject such zones. M.

## SRV2-15. The ha-control manifest still mounts the legacy app token

- P3, workaround, size S
- Where: `k8s/manifests/control.yaml`
- Problem: ha-control no longer reads `CONTROL_TOKEN`, but images built before that change do not start without it, and manifests reach the cluster before new images.
- Fix: Once the new image is pinned, remove `CONTROL_TOKEN_FILE` and the `token` key from the manifest. S.

## SRV2-16. The skip-occurrence code and test cover a state that cannot occur

- P3, dead-code, size S
- Where: `sched/store/schedule.rs:453-461`, `sched/store/schedule.rs:808`, `solutions/scheduler/README.md:83-86`
- Problem: `skip_next_occurrence` closes a pending FIRE of the skipped run, but that event is created only when the run is due, and then `next_due` has already moved on. The README describes the branch as behaviour, and its test inserts the impossible event by hand.
- Fix: Remove the branch, the test and the README lines. S.

## SRV2-17. Unused functions, types and dependencies

- P3, dead-code, size S
- Where: `sched/domain/rule.rs:201`, `sched/domain/event.rs:144`, `sched/domain/event.rs:253-258`, `sched/domain/timer.rs:49-54`, `sched/domain/occurrence.rs:28`, `sched/api/auth.rs:47`, `sched/store/vpn.rs:273`, `sched/store/push.rs:334`, `sched/store/schedule.rs:720`, `sched/store/status.rs:129-130`, `packages/rust/home-worker/src/lib.rs`, `bridge/ledger.rs:241`, `packages/rust/home-sqlite/Cargo.toml:13`
- Problem: These have no production caller: `Rule::next_inclusive`, `Lease`, `order_events`/`compare_events`, `TimerState::is_active`/`is_finished`, `RingWindow::is_open`, `Interceptor for BearerAuth`, `vpn_peer`, `list_push_devices`, the `_ring_window` parameter of `close_occurrence`, two `const _` lines, `AlwaysReady` and `Gate`/`with_gate` in home-worker, `is_permanent` in home-proto, and the `tracing` dependency of home-sqlite. `Ledger::prune` is also never called, so the 30-day ledger retention applies only at startup.
- Fix: Delete them. Call `Ledger::prune` periodically or drop it. S.

## SRV2-18. ha-bridge binaries and the scheduler repeat the same code

- P3, design, size M
- Where: `bridge/scenario/ledger.rs`, `bridge/ledger.rs`, `bridge/scenario_app.rs:175`, `bridge/{bridge,control}.rs`, `sched/store/{scenario.rs:284,schedule.rs:699,task.rs:151,timer.rs:41}`, `sched/api/{vpn.rs:312,notifications.rs:443,push.rs:245}`
- Problem: Two ledgers copy the same persistence code, ha-scenario has its own worker loop beside home-worker, and HA error handling and client setup are copied between three apps. The scheduler has four `idempotency_lookup` functions and three copies of `blocking` and `store_error`. Copies already differ: only one worker loop logs errors (SRV2-11).
- Fix: Share one JSON ledger store, let home-worker support the scenario executor's concurrency, and extract the scheduler helpers. M.

## SRV2-19. Localised errors are chosen by matching English sentences

- P3, design, size M
- Where: `sched/api/text.rs:43`, `solutions/intercom/crates/intercom/src/api/text.rs:21-47`
- Problem: The translation key comes from comparing an error's full English text. Rewording a message silently changes what the app shows to a generic error, and many scheduler messages already have no key.
- Fix: Put an error code enum in `DomainError` and map the code to a key. M.

## SRV2-20. HA discovery and scenario listing do more work than needed

- P3, performance, size M
- Where: `bridge/discovery.rs:100-206`, `sched/store/scenario.rs:93-109`, `sched/store/scenario.rs:374-390`, `sched/api/access.rs:199`, `sched/app.rs:101`
- Problem: After the 3 s cache expires, discovery makes about seven HA calls in sequence, including a new WebSocket, and parallel requests each repeat them. `list_scenarios` runs an extra query per scenario that scans schedule JSON. The access API and the access reload call SQLite directly on async threads, unlike the other handlers, and the reload ignores errors.
- Fix: Share one in-flight discovery and run its calls in parallel, load scenario schedules with one query, and use `blocking` in the access handlers. M.

## SRV2-21. Deleted schedules, finished timers and revoked tokens are never purged

- P3, design, size S
- Where: `sched/store/status.rs:107-116`
- Problem: Retention removes only old events and idempotency keys. Soft-deleted schedules, finished timers and revoked tokens stay in the database forever, so it grows with every timer used.
- Fix: Purge these rows after the event retention period. S.

## SRV2-22. A dropped intercom connection can keep an endpoint online and a call busy

- P3, bug, size M
- Where: `solutions/intercom/crates/intercom/src/service.rs:255-269`
- Problem: `Watch` streams have no heartbeat or TCP keepalive. If a client loses its network without closing the connection, the server can keep it online and its call busy until the 3600 s call limit.
- Evidence: plausible. The code has no liveness check, but this was not reproduced; the proxy's keepalive probably covers clients behind it, leaving direct connections.
- Fix: Send a periodic heartbeat on `Watch` and close streams whose send fails. M.

## SRV2-24. CI does not check that generated protobuf code matches the proto files

- P3, tests, size S
- Where: `packages/rust/home-proto/generate.sh`, `.github/workflows/`, `platform/`
- Problem: `generate.sh --check` exists, but nothing runs it. A proto change without regeneration passes CI with old Rust code.
- Fix: Run `generate.sh --check` in the quality workflow when proto or generated files change. S.
