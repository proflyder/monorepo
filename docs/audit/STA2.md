# STA2. Station protocols and radio

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `origin/develop` = `ec2d00fc`. Paths starting with `crates/` are under `projects/station/pulsar/satellite/`; `docs/`, `README.md` and `radio/` without a prefix are under `projects/station/pulsar/`.

## STA2-10. Four golden files of `pulsar-esphome` are read by nothing, and a fifth is a diverging copy

- P3, dead-code, size S
- Where: `crates/pulsar-esphome/tests/golden/proto.txt`, `crates/pulsar-esphome/tests/golden/selftest_commands.txt`, `crates/pulsar-esphome/tests/golden/selftest_dump_noise.txt`, `crates/pulsar-esphome/tests/golden/selftest_dump_plain.txt`, `crates/pulsar-esphome/tests/golden/selftest_raw.txt`
- Problem: The first four files (292 lines) look like test coverage but no test reads them. `proto.txt` is byte-identical to the copy in `esphome-proto`. `selftest_raw.txt` is used in both crates, and the copies already differ by two comment lines.
- Fix: Delete the four files and their allowlist entries, and keep one `selftest_raw.txt` for both crates. S.

## STA2-11. Production code that only tests use, a duplicate benchmark binary and an unused dependency

- P3, dead-code, size S
- Where: `crates/esphome-proto/src/entity.rs:194`, `crates/esphome-proto/src/session.rs:78`, `crates/pulsar-zbhci/src/frame.rs:88`, `crates/pulsar-zbhci/src/bytes.rs:33`, `crates/pulsar-motion/src/bin/motion_bench.rs`, `crates/pulsar-zigbee/Cargo.toml:19`
- Problem: `EntityKindTag` with `EntityKind::tag()`, `Session::handshake_done()` and `get_be64` have only test callers. `Encoder<Frame> for FrameCodec` has no caller at all; frames are built with `build_frame`. The `motion_bench` binary does the same as `pulsar --motion-bench` and has its own Bazel target. The `libc` dev-dependency of `pulsar-zigbee` is not used by its sources or tests.
- Fix: Remove them. Tests can match on `EntityKind` directly. S.

## STA2-12. `publish()` repeats the same block for seven entity kinds

- P3, design, size S
- Where: `crates/pulsar-esphome/src/server/entities.rs:422`
- Problem: The switch, binary sensor, sensor, number, text, select and text sensor arms are the same "check listed, insert, send" block and differ only in the `EntityState` variant. A change to the publishing rule has to be made seven times, and a missed arm would go unnoticed.
- Fix: Map each arm to `(key, EntityState)` and run the block once. S.
