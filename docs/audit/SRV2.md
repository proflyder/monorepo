# SRV2. Scheduler and executors

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `develop` at `ec2d00fc`. Short paths: `sched/` = `solutions/scheduler/crates/scheduler/src/`, `bridge/` = `solutions/ha-bridge/crates/ha-bridge/src/`, `k8s/` = `projects/home/kubernetes/scheduler/`.

## SRV2-12. Recurring times are converted with a fixed January offset

- P3, bug, size M
- Where: `sched/domain/rule.rs:456`, `sched/domain/rule.rs:500`, `sched/store/scenario.rs:920`, `solutions/scheduler/README.md:56`
- Problem: Local time is converted through a reference week in January 2026. In a zone with summer time, a daily 07:00 alarm created in July fires at 08:00 from its first day. The README leaves DST to the client, but the client sends local time and a zone, so it cannot correct this. The home zone has no DST, so today this affects only reuse and travel.
- Fix: Store local time with the zone and compute each run with tzdb; use literal expected timestamps in the test. If DST stays unsupported, reject such zones. M.
- Open: storing UTC without a zone is a documented decision. The owner chooses between keeping the zone with each schedule (schema migration and new edit semantics) and refusing zones with summer time.

## SRV2-15. The ha-control manifest still mounts the legacy app token

- P3, workaround, size S
- Where: `k8s/manifests/control.yaml`
- Problem: ha-control no longer reads `CONTROL_TOKEN`, but images built before that change do not start without it, and manifests reach the cluster before new images.
- Fix: Once the new image is pinned, remove `CONTROL_TOKEN_FILE` and the `token` key from the manifest. S.

## SRV2-24. CI does not check that generated protobuf code matches the proto files

- P3, tests, size S
- Where: `packages/rust/home-proto/generate.sh`, `.github/workflows/`, `platform/`
- Problem: `generate.sh --check` exists, but nothing runs it. A proto change without regeneration passes CI with old Rust code.
- Fix: Run `generate.sh --check` in the quality workflow when proto or generated files change. S.
