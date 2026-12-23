# APP1. Bulb

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `solutions/bulb/` unless they start with another top-level directory.

## APP1-15. Three Bazel tests never run in CI, and GPU tests pass without testing anything

- P3, tests, size M
- Where: `platform/ci/units.mjs`, `engine/core/BUILD.bazel`, `engine/BUILD.bazel`
- Problem: `ring_test`, `probe_test`, `hud_contrast_test` and `command_test` are not in the `bulb-engine` unit, and its only build target is the binary, so the shared PR job does not pick them up either. CI installs no software Vulkan driver, so tests that need a GPU print "skipped: no GPU adapter" and pass.
- Fix: add the targets to the unit, install a software Vulkan driver in that job, and run it with `--test_env=BULB_REQUIRE_GPU=1`, which turns a missing adapter into a failure. The tests already read the variable; what is left is in `platform/ci`. S
