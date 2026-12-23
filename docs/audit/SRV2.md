# SRV2. Scheduler and executors

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `develop` at `ec2d00fc`. Short paths: `sched/` = `solutions/scheduler/crates/scheduler/src/`, `bridge/` = `solutions/ha-bridge/crates/ha-bridge/src/`, `k8s/` = `projects/home/kubernetes/scheduler/`.

## SRV2-01. A one-second Home Assistant failure delays an alarm, timer or phone command by the whole lease

- P2, bug, size M
- Where: `packages/rust/home-worker/src/lib.rs:247`, `packages/rust/home-worker/src/lib.rs:257`, `bridge/bridge.rs:226`, `bridge/control.rs:154`, `bridge/control_config.rs:247`, `k8s/manifests/bridge.yaml:73`, `k8s/manifests/scenario.yaml:73`
- Problem: On a transient error the handler returns `Outcome::Retry` and the worker just moves on. The event stays leased until the lease ends: 300 s for ha-bridge and ha-control, 3600 s for ha-scenario. If HA fails for one second when an alarm is due, the sound starts about five minutes late. A failed ack also drops the rest of the leased batch for the same time.
- Fix: Add a release/nack RPC with a short retry delay and call it on `Retry` and for the unprocessed rest of a batch. M.

## SRV2-02. ha-control can replay an old command after a newer one

- P2, bug, size M
- Where: `bridge/control.rs:148-169`, `bridge/control_config.rs:247`, `sched/store/event.rs:185-215`
- Problem: A command whose HA call times out is retried after 300 s, up to the scheduler's five attempts, although HA may have applied it. Commands have no expiry and are not checked against newer ones. Example: "lamp on" times out but works, the user turns the lamp off, and five minutes later it turns on by itself. Button presses and spoken phrases repeat the same way.
- Fix: Give commands a short expiry, skip a retry when a newer command exists for the same entry, and do not retry non-idempotent actions after an ambiguous timeout. M; do it together with SRV2-01.

## SRV2-03. Time-triggered scenarios are closed after 15 minutes, so their retry never happens and long runs are recorded as skipped

- P2, bug, size S
- Where: `sched/store/tick.rs:333-336`, `sched/store/tick.rs:134-162`, `sched/store/schedule.rs:720`, `k8s/manifests/scenario.yaml:73`
- Problem: `advance_schedule` gives every kind except Task a 900 s ring window. When it ends, the scenario's leased FIRE becomes `SKIPPED ring_window_expired`. The scenario lease is 3600 s, so the documented retry before the first step cannot be delivered. A run with more than 15 minutes of delays executes, but its final ack is ignored and history shows it as skipped.
- Fix: Treat `ScheduleKind::Scenario` like Task in `advance_schedule` (no ring window) and test both cases. S.

## SRV2-04. A stale or partial catalog turns a temporary HA outage into a permanent failure

- P2, bug, size M
- Where: `bridge/discovery.rs:313-322`, `bridge/scenario/executor.rs:380-381`, `bridge/discovery.rs:129-138`, `bridge/control.rs:87-91`
- Problem: When HA is down, discovery returns the last catalog with `states_ok=false`. The scenario executor ignores that flag, marks the run as started, fails its first step and acks FAILED, so there is no retry. The README promises a retry when HA is unavailable. Similarly, if only the label template call fails, all scripts vanish from the cached catalog and commands for them fail permanently as "not in the catalog".
- Fix: Return `Retry` before the first step when `states_ok` is false. When a sub-query fails, keep the previous catalog and mark it stale. S-M.

## SRV2-05. The scheduler backup is written to a different directory from the one checks and restore use

- P2, bug, size S
- Where: `k8s/backup.sh:7`, `platform/mise-tasks/admin/scheduler-backup.sh`, `platform/ops/backups.mjs:108`, `platform/ops/backups.mjs:116`, `k8s/README.md:116`, `docs/REBUILD.md:210-213`
- Problem: The script defaults to `secrets/local/backups/scheduler/`, and the mise wrapper passes no directory. The backup check, the README and the rebuild runbook all use `local-data/local/backups/scheduler/`. A new backup is therefore not verified, and a restore by the runbook takes an older copy or finds none.
- Fix: Change the default in `backup.sh` to `local-data/local/backups/scheduler`. S.
- Also reported as: CI1-03

## SRV2-06. backup.sh scales the scheduler down without suspending Flux, and skips the scenario ledger

- P2, bug, size M
- Where: `k8s/backup.sh:9`, `k8s/backup.sh:39-42`, `projects/home/kubernetes/flux/` (Kustomization `app-ha-executors`, interval 1m)
- Problem: The script sets replicas to 0 and copies the SQLite files. Flux reconciles the same Deployments every minute and can restore `replicas: 1` during the copy, after the "no pods" check, giving an inconsistent database copy. `DEPS` also omits ha-scenario, although the README says the ledger volumes are copied.
- Evidence: plausible for the Flux race: the manifests set `replicas` and the script never suspends the Kustomization, but it was not run against a cluster. The missing ha-scenario volume is confirmed.
- Fix: Suspend and resume the Kustomization inside the script's trap, or use SQLite's online backup. Add ha-scenario. S-M.

## SRV2-07. A scenario whose one-shot trigger has fired cannot be edited or enabled again

- P2, bug, size S
- Where: `sched/store/scenario.rs:66-91`, `sched/store/scenario.rs:179-200`, `sched/store/scenario.rs:400`
- Problem: Every update recomputes the next run of all triggers and rejects a ONCE date in the past. After a one-shot scenario runs, even changing its name fails with "one-shot date is in the past or does not exist", as does turning it off and on. The user must first change or remove the old trigger. The Android editor offers this trigger type.
- Fix: Accept an unchanged past ONCE trigger as exhausted, and validate the date only for new or changed triggers. S.

## SRV2-08. Cancelling a timer that has fired does not cancel its undelivered announcement

- P2, bug, size S
- Where: `sched/store/timer.rs:248-301`, `bridge/domain/plan.rs`
- Problem: Cancelling a fired timer adds a STOP but leaves its pending or leased FIRE. The bridge skips STOP for timers. If HA or the bridge was unavailable when the timer fired, the cancelled timer is still announced once delivery recovers.
- Fix: Mark an undelivered FIRE as SKIPPED in the cancel transaction, as closing an alarm occurrence does. S.

## SRV2-09. An alarm turned off during snooze still rings

- P2, bug, size S
- Where: `sched/store/schedule.rs:370-431`, `projects/mobile/android/features/alarms/impl/src/main` (`AlarmActions.kt`, `AlarmsViewModel.kt:141`)
- Problem: `set_schedule_enabled(false)` clears the next run but keeps the active occurrence and its snooze. A user who snoozes an alarm and then turns it off still hears it when the snooze ends.
- Fix: When disabling, clear the snooze and close a snoozed occurrence. S.

## SRV2-10. A dead worker task leaves the executor pod healthy, while a scheduler outage restarts healthy executors

- P2, design, size M
- Where: `bridge/app.rs:62-69`, `bridge/control_health.rs:56`, `bridge/scenario_app.rs`, `packages/rust/home-runtime`, `k8s/manifests/{bridge,control,scenario}.yaml`
- Problem: The executors wait only for a stop signal, and the supervisor does not report a panicked task. The bridge and scenario probes run a separate process that asks the scheduler for status; the control probe is a static `/healthz`. If the worker dies, the pod stays green and alarms are not delivered. Conversely, a scheduler outage of over five minutes makes the liveness probe restart ha-scenario and interrupts running delays.
- Fix: Exit the process when the worker task ends unexpectedly, and base liveness on a local worker heartbeat, with scheduler reachability only in readiness. M.

## SRV2-11. ha-bridge and ha-control never log failed leases or acks

- P3, bug, size S
- Where: `packages/rust/home-worker/src/lib.rs:202`, `packages/rust/home-worker/src/lib.rs:253-257`
- Problem: Lease errors are bound to `_error` and ack errors only stop the batch. With a wrong service token or an unreachable scheduler, the pod idles with nothing in its log.
- Fix: Log both errors with `tracing`, only when the state changes or at a limited rate. S.

## SRV2-12. Recurring times are converted with a fixed January offset

- P3, bug, size M
- Where: `sched/domain/rule.rs:456`, `sched/domain/rule.rs:500`, `sched/store/scenario.rs:920`, `solutions/scheduler/README.md:56`
- Problem: Local time is converted through a reference week in January 2026. In a zone with summer time, a daily 07:00 alarm created in July fires at 08:00 from its first day. The README leaves DST to the client, but the client sends local time and a zone, so it cannot correct this. The home zone has no DST, so today this affects only reuse and travel.
- Fix: Store local time with the zone and compute each run with tzdb; use literal expected timestamps in the test. If DST stays unsupported, reject such zones. M.

## SRV2-13. Executor attempt limits are above the scheduler's and never apply

- P3, bug, size S
- Where: `sched/config.rs:17`, `sched/store/event.rs:185-215`, `bridge/config.rs:155-161`, `bridge/scenario_config.rs:14`
- Problem: The executors give up after 10 attempts, but the scheduler fails an event after 5, and the manifests do not change that. History then shows "lease attempts exhausted" instead of the HA error, and the README's 10 attempts are wrong.
- Fix: Keep one limit in the scheduler, pass it with the lease and remove the executor settings. S.

## SRV2-14. The ha-bridge solution contains this home's entity ids and time zone

- P3, design, size S
- Where: `bridge/catalog/volume.rs:5-7`, `bridge/catalog/mod.rs:49-50`, `bridge/scenario_config.rs:11`
- Problem: The speaker's volume entity ids, `script.speak_text` and the home time zone are constants in a reusable solution. `docs/MONOREPO.md` says solutions do not hold project details. The player entity is already configured through `CONTROL_PLAYER_ENTITY`.
- Fix: Move these values to environment variables set in the project's manifests. S.

## SRV2-15. ha-control requires the legacy app token only for its own healthcheck command

- P3, workaround, size S
- Where: `bridge/control_config.rs:115-120`, `bridge/control_health.rs:56`, `k8s/deploy.sh`
- Problem: `CONTROL_TOKEN` is mandatory at startup but used only by `ha-control -healthcheck`, which only `deploy.sh` calls. Kubernetes probes use `/healthz`. Removing the legacy token would stop ha-control from starting. The `CONTROL_LABEL` guard is a similar leftover.
- Fix: Use the service token or `/healthz` in the healthcheck, then remove `CONTROL_TOKEN` and `CONTROL_LABEL`. S.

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

## SRV2-23. READMEs and script help describe things that do not exist

- P3, docs, size S
- Where: `solutions/scheduler/README.md:252`, `solutions/ha-bridge/README.md:129`, `solutions/intercom/README.md:105`, `k8s/README.md:32`, `k8s/deploy.sh`, `k8s/nft/apply.sh`
- Problem: The scheduler README gives `GET /v1/access/me`; the route is `/v1/me`. The ha-bridge and intercom READMEs refer to `--help`, but those binaries ignore it and start the service. The k8s README says Flux keeps `ConfigMap/scheduler-preflight`, but its file is not in `kustomization.yaml`. `--help` in the two scripts prints only `set -euo pipefail`, because it prints header comments that were removed.
- Fix: Correct the READMEs, delete the empty ConfigMap, and print help from a heredoc. S.

## SRV2-24. CI does not check that generated protobuf code matches the proto files

- P3, tests, size S
- Where: `packages/rust/home-proto/generate.sh`, `.github/workflows/`, `platform/`
- Problem: `generate.sh --check` exists, but nothing runs it. A proto change without regeneration passes CI with old Rust code.
- Fix: Run `generate.sh --check` in the quality workflow when proto or generated files change. S.
