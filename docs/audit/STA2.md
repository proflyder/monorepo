# STA2. Station protocols and radio

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `origin/develop` = `ec2d00fc`. Paths starting with `crates/` are under `projects/station/pulsar/satellite/`; `docs/`, `README.md` and `radio/` without a prefix are under `projects/station/pulsar/`.

## STA2-10. Three golden files of `pulsar-esphome` are read by nothing

- P3, dead-code, size S
- Where: `crates/pulsar-esphome/tests/golden/selftest_commands.txt`, `crates/pulsar-esphome/tests/golden/selftest_dump_noise.txt`, `crates/pulsar-esphome/tests/golden/selftest_dump_plain.txt`
- Problem: They look like test coverage but no test reads them.
- Fix: Delete them together with their three lines in `platform/quality/cyrillic-allowlist.txt`. S.
- Open because: the language check fails if only the files go, and the allowlist belongs to the quality gates, which another change edits at the same time.
