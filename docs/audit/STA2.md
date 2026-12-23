# STA2. Station protocols and radio

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `origin/develop` = `ec2d00fc`. Paths starting with `crates/` are under `projects/station/pulsar/satellite/`; `docs/`, `README.md` and `radio/` without a prefix are under `projects/station/pulsar/`.

The Zigbee runtime is switched off in this fork (`FEATURES.zigbee = false`, `crates/pulsar/src/controller/wiring.rs:35`). The three Zigbee bugs (STA2-03, 04, 05) therefore cannot occur on the live speaker today. They are rated P3 for that reason and should be fixed before the flag is turned on.

## STA2-01. The Pulsar docs send the reader to file headers and rustdoc that no longer exist, so two contracts are not written down

- P2, docs, size M
- Where: `docs/zigbee.md:18`, `docs/zigbee.md:22`, `docs/zigbee.md:58`, `docs/zigbee.md:131`, `docs/zigbee.md:138`, `docs/architecture.md:38`, `docs/architecture.md:124`, `docs/architecture.md:204`, `docs/architecture.md:479`, `docs/development.md:182`, `docs/hardware.md:117`, `docs/voice.md:79`
- Problem: The no-comments rule removed the headers, but the links to them stayed. `zigbee.md:138` says the coordinator frame layouts are "only in the header comment of `coordinator.c`", and `development.md:182` says the supervisor contract "is the header of `supervise.sh`; it is not restated here". Both files now start directly with code. The byte layouts of the 0x0Axx/0x8Axx messages and the supervisor's exit-code and rollback contract can only be recovered by reading the source.
- Fix: Write the coordinator and router frame tables into `docs/zigbee.md` and the supervisor contract into `docs/development.md`. Point the other links at the README code notes or remove them. M.
- Also reported as: STA3-13

## STA2-02. The motion accept thread spins when `accept` keeps failing

- P3, bug, size S
- Where: `crates/pulsar-motion/src/server.rs:64`
- Problem: `listener.incoming().flatten()` drops every accept error and retries at once. If the process is out of file descriptors (EMFILE/ENFILE) while a connection is waiting, `accept` fails immediately each time. The `motion-accept` thread then uses a full CPU core at normal priority, with nothing in the log, on a device that also runs wake-word detection.
- Fix: Match on the accept result, log the first failure and sleep 500 ms on resource exhaustion. The errno test is already duplicated in the two servers above, so move it to a shared helper and use it in all three. S.

## STA2-03. One lost energy-scan reply blocks Zigbee scans and state polling until the radio restarts

- P3, bug, size S
- Where: `crates/pulsar-zbhci/src/link.rs:297`, `crates/pulsar-zigbee/src/coordinator.rs:413`, `crates/pulsar-zigbee/src/coordinator.rs:598`
- Problem: If the radio acknowledges the scan but its 0x8A06 reply is lost or corrupt, the hold timer only logs a warning and releases the send queue. `Coordinator.scan` stays set, so the client never gets a confirm, every later scan is refused, and `sweep` stops polling the network state.
- Fix: Emit a link event when the hold expires, keep accepting a late reply for a bounded time, then clear `scan` and confirm it with an error. Add a test without a reply. S.

## STA2-04. The Zigbee router and the firmware check each depend on one request whose reply is never retried

- P3, bug, size S
- Where: `crates/pulsar-zigbee/src/router.rs:146`, `crates/pulsar-zigbee/src/service.rs:422`, `crates/pulsar-zigbee/src/service.rs:588`
- Problem: After a boot the router sends the network-info request once. If the 0x8045 reply is corrupt or lost, `ready` stays false and `join`/`leave` are ignored until an unsolicited "joined" message or another boot. `APP_INFO_REQ` is also sent once per boot; if its reply is lost, the 10 s timer goes straight to `flash()` and rewrites a radio that is healthy.
- Fix: Repeat both requests on a timer until the reply arrives, and flash only after several unanswered identification requests. S.

## STA2-05. Most Zigbee start failures are never retried

- P3, bug, size S
- Where: `crates/pulsar-zigbee/src/service.rs:412`, `crates/pulsar-zigbee/src/service.rs:479`, `crates/pulsar-zigbee/src/service.rs:589`
- Problem: The 60 s retry is armed only when the radio did not identify itself. If the tty cannot be opened (at start, after a flash, or on the retry itself) or the deCONZ port is taken, the service enters `Failed` and stays there until Pulsar restarts, even if the cause is gone a second later.
- Fix: Arm the retry in `fail()` for I/O causes and keep only "the radio does not take this firmware" final. S.

## STA2-06. Motion frames are sent too early when one PCM write is larger than 12 KB

- P3, bug, size S
- Where: `crates/pulsar-motion/src/tap.rs:173`, `crates/pulsar-motion/src/hub.rs:150`
- Problem: `feed` splits the PCM into 12 288-byte pieces and gives every piece the same `due` time. The analysis restarts its clock at `chunk.due` for each piece, so frames of the second and later pieces are released together instead of 10 ms apart. The visualization then runs ahead of the sound by up to 64 ms per piece (48 kHz, 16-bit stereo).
- Evidence: plausible. The timing error follows from the code, and the unit test for split writes uses a zero delay and checks only sizes. Missing: the real size of one `audio_write` from sendspin-cpp, whose source is not in the tree. With writes of 12 288 bytes or less there is no effect.
- Fix: Advance `due` by the duration of each piece (the format is in `Shared`) and test it with two pieces. S.

## STA2-07. The README describes a motion allow-list deploy path that was removed

- P3, docs, size S
- Where: `README.md:639`
- Problem: It says `_station-deploy.yml` takes `motion_allow` from `secret/ci/deploy-station` and writes it into HA. That workflow does not exist; `station-updater` in K3s does this from `secret/k8s/home-assistant/station-updater`. Someone changing the address by this text would edit a secret nothing reads.
- Fix: Describe `station-updater` and link its README. S.

## STA2-08. The port-offset section gives the wrong number of ports

- P3, docs, size S
- Where: `docs/architecture.md:508`
- Problem: It lists five base ports, then says the offset is added to "all four". The code shifts six: the metrics port 9101 is missing from the list.
- Fix: Add 9101 and drop the count. S.

## STA2-09. The README code note for `api.proto` names a file that does not exist

- P3, docs, size S
- Where: `README.md:821`
- Problem: It says the hand-written messages are in `src/proto.rs`. They are in `src/pb/mod.rs`, with the message numbers in `src/pb/msg.rs`.
- Fix: Correct the path. S.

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
