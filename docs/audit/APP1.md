# APP1. Bulb

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `solutions/bulb/` unless they start with another top-level directory.

## APP1-15. Three Bazel tests never run in CI, and GPU tests pass without testing anything

- P3, tests, size M
- Where: `platform/ci/units.mjs:703`, `engine/core/BUILD.bazel:86`, `engine/core/BUILD.bazel:95`, `engine/BUILD.bazel:121`, `engine/tests/snapshot.rs:35`, `engine/core/tests/packages.rs:116`
- Problem: `ring_test`, `probe_test` and `hud_contrast_test` are not in the `bulb-engine` unit, and its only build target is the binary, so the shared PR job does not pick them up either. Tests that need a GPU print "skipped: no GPU adapter" and return success, and CI installs no software Vulkan driver. Package rendering, reload and snapshots are therefore green in CI without running.
- Fix: add the targets to the unit, install a software Vulkan driver in that job, and make a missing adapter a failure when a CI variable is set. M

## APP1-16. The Android native test covers part of the JNI exports, and the asset test misses the spill shader

- P3, tests, size S
- Where: `android/test/jni_test.sh`, `android/test/apk_test.sh`
- Problem: the symbol check lists 7 of the 13 `Java_app_bulb_Motion_*` functions, and the APK check does not look for `spill.vert` and `spill.frag`. A lost export or asset passes CI and fails when the Music screen opens.
- Fix: take the list of names from `Motion.kt` native declarations and check every file in `assets/bulb`. S
