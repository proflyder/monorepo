# APP1. Bulb

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `solutions/bulb/` unless they start with another top-level directory.

## APP1-14. HUD connection errors are never written to the log

- P3, bug, size S
- Where: `engine/core/src/fetch.rs:163`
- Problem: `record` replaces the error with `failed = true`. A wrong token, a TLS error, a changed response format and a dead server all look like "link lost", and the log has nothing to tell them apart. `media/station.rs` logs the same kind of failure.
- Fix: log the first error and each change through the existing `ChangeLog` pattern, without the URL query. S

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

## APP1-17. The logon provider DLL is downloaded in full on every update check

- P3, performance, size S
- Where: `engine/core/src/update.rs:506`
- Problem: `stage_logon_provider` downloads the DLL and its attestation and verifies them before it compares the hash with the installed and staged files. With the option on this happens every six hours with nothing to install. The engine path compares versions first.
- Fix: fetch `SHA256SUMS` first and compare its entry; download only on a difference. S

## APP1-18. The macOS media poll starts two to four processes every second

- P3, performance, size M
- Where: `engine/core/src/media/apple.rs:107`, `engine/core/src/media/apple.rs:122`
- Problem: every second it runs `pgrep` for each of the two players and one `osascript` for each running player, also while the screen is locked or the display sleeps. On a laptop this is constant wake-ups and process starts for a one-line caption.
- Fix: check running apps through `NSWorkspace`, run the script in process, and stop polling while the engine is paused. M

## APP1-19. `render.max_scale` is a setting that does nothing, and several functions have no production caller

- P3, dead-code, size S
- Where: `engine/core/src/config.rs:157`, `engine/core/src/fetch.rs:151`, `engine/core/src/fetch.rs:214`, `engine/core/src/engine.rs:216`, `engine/core/src/feed.rs:199`, `engine/core/src/hud/text.rs:104`, `engine/core/src/hud/layout.rs:79`, `engine/core/src/hud/data.rs:30`, `engine/core/src/hud/palette.rs:455`, `engine/wallpapers/bulb/src/layout.rs:99`, `src/pipeline.rs:7`
- Problem: `max_scale` is parsed and clamped, and nothing reads it. `Fonts::has_faces` and `pipeline::SECTION` have no users. `Poller::set_paused` has no caller, so its `paused` flag is always false. Nothing creates `Op::Line`, though layout and paint handle it. `Snapshot::uptime` is never shown. `Shared::generation`, `Engine::has_panel`, `Feed::buffered` and the colour-blindness functions in `palette.rs` are public API used only by tests. `bar_count` always gets `live = true`.
- Fix: delete the unused items with their branches and move test helpers into the test modules. S

## APP1-21. The engine log always says version 0.1.0

- P3, bug, size S
- Where: `engine/src/main.rs:230`, `engine/BUILD.bazel:8`
- Problem: the start line prints `CARGO_PKG_VERSION`, a constant in the build file, while releases get their version in CI. After an update or a rollback the log does not show which release is running.
- Fix: print the version from `release.json` next to the exe and "dev" when its hash does not match. S
