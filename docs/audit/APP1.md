# APP1. Bulb

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `solutions/bulb/` unless they start with another top-level directory.

## APP1-01. After a self-update nothing restarts a crashing engine, so the automatic rollback does not start

- P2, bug, size M
- Where: `engine/core/src/update.rs:551`, `engine/core/src/update.rs:575`, `engine/core/src/install.rs:73`
- Problem: `restart()` starts the new exe as a plain child process and exits with 0. The scheduled task has `RestartOnFailure` and a logon trigger only, and the process it started has just finished successfully. If the new version crashes at start, nobody starts it again: the wallpaper stays off until the next logon, and the probation counter grows by one per logon instead of one per minute. README "Self-update" relies on the crash loop ("it crashes at start and gets restarted") to reach the fourth start and roll back. Crash recovery is also lost for a healthy version from its first self-update until the next logon.
- Evidence: the exit code, the spawn and the task XML are `confirmed` by reading. That Task Scheduler does not supervise a child after its action process exits with 0 is `plausible`: it follows from how the setting is documented, but was not tried on Windows.
- Fix: exit with a non-zero code (the host already uses 75 for this) and let the task restart the replaced exe, or run `schtasks /Run` for the task after the old process ends. Cover the choice with a test of the restart path. M

## APP1-02. Scene motion becomes choppy and then stops after hours of uptime because phases and time are `f32`

- P2, bug, size M
- Where: `src/lib.rs:289`, `src/lib.rs:291`, `src/lib.rs:296`, `src/lib.rs:106`, `engine/core/src/engine.rs:291`, `src/ffi.rs:265`, `web/engine.js:153`
- Problem: flow phases `current[7]` and `current[12]` grow without wrapping, and every step adds a small `f32` increment. Once the increment is below half the spacing of `f32` values at that phase, the addition does nothing. Scene time has the same problem: `t * 100 - tick` loses the fraction between ticks. A wallpaper process runs for days, so the drop stops moving when no music plays and moves in jumps when it does.
- Fix: keep phases and time in `f64` inside `Scene`, pass the tick fraction to `sample` instead of absolute seconds, and wrap phases before writing the snapshot. The shaders use several frequencies of `t`, so wrap at a common period or accumulate one phase per frequency. Add a test that starts from a large tick. M

## APP1-03. macOS system audio is started once and never recovers from a failure

- P2, bug, size M
- Where: `engine/core/src/audio/sck.rs:170`, `engine/core/src/audio/sck.rs:200`, `engine/core/src/audio/sck.rs:220`, `engine/core/src/audio/sck.rs:325`, `engine/core/src/audio/permission.rs:139`
- Problem: `ScreenCaptureSource::spawn` returns `Ok` before capture starts, and `AwaitPermission` never spawns again once it has a source. "No display", an error from `startCapture` or missing content only change the status text. The stream has no delegate, so a stop after start is not noticed at all. System audio is then silent until the engine restarts. The Windows source reopens its device.
- Evidence: the failures at start are `confirmed` by reading to the end of the path. A stop at run time (first display unplugged, sleep, permission revoked) is `plausible`: Apple reports it through `stream:didStopWithError:`, which nobody receives here; not reproduced.
- Fix: set an `SCStreamDelegate`, mark the source dead on a start error or a stop, and let `AwaitPermission` drop it and retry with its existing 10 s interval. M

## APP1-04. Track titles in scripts outside two font families are drawn as missing glyphs

- P2, bug, size M
- Where: `engine/core/src/hud/text.rs:46`, `engine/core/src/hud/text.rs:75`
- Problem: `Fonts::system` keeps only faces of one monospace and one display family and drops the rest of the system fonts to save memory. The text layout can fall back only to fonts in this database. A Japanese, Chinese, Korean, Arabic or emoji title from now playing has no glyphs in Segoe UI Variable, Consolas or Menlo and shows boxes or nothing. README mentions the trimming but not this effect.
- Evidence: `plausible`. The trimming and the absence of any other font source are confirmed by reading; the picture was not rendered.
- Fix: keep the slim database, and when a string has characters without a glyph, load the matching system face on demand. M

## APP1-05. GLSL for Android and the web wallpaper is copied by hand, the spill shader has no generator, and CI checks neither

- P2, design, size M
- Where: `build.cjs:6`, `android.ps1:11`, `wallpaper/build.cjs:86`, `android/src/main/assets/bulb/spill.frag`, `platform/ci/units.mjs:753`
- Problem: `shaders/*.wgsl` is the source, and the GLSL in `android/src/main/assets/bulb/` is a committed copy. README tells to rebuild and copy it from `dist/`, but `build.cjs` generates only tide and ribbon, so following the instruction leaves `spill.vert` and `spill.frag` stale. No test compares the two, and a change in `shaders/**` does not trigger the `bulb-android` unit. A shader fix reaches the native engine while the phone keeps the old picture with green CI.
- Fix: generate all three shaders in one Bazel rule with the pinned `naga` crate and use its output in the Android assets, or add a test that regenerates and compares. Add `solutions/bulb/shaders/**` to the unit paths. M

## APP1-06. Weather location is looked up once at start and never retried

- P2, bug, size S
- Where: `engine/core/src/fetch.rs:191`, `engine/core/src/geo.rs:109`
- Problem: the HUD thread builds its URL once. If the network is not up yet when the wallpaper starts at logon and the cache is older than a day, `locate` returns nothing and the engine asks for the HUD without coordinates until it restarts. The one-day cache also has no effect inside a running process: a laptop moved to another city keeps the old weather.
- Fix: resolve the location inside the poll loop: again when it is missing, with a backoff, and once a day when it is known. Use an expired cache entry while the lookup fails. S

## APP1-07. An invalid shader in a hot-reloaded package can crash the engine instead of keeping the old version

- P2, bug, size S
- Where: `engine/core/src/wallpaper/package/mod.rs:405`, `engine/core/src/wallpaper/package/mod.rs:427`, `engine/core/src/wallpaper/package/mod.rs:491`
- Problem: `reload_if_changed` replaces `self.package` as soon as the manifest loads. If wgpu then rejects the pipelines, `refresh` keeps the old `View` and logs "keeping the previous version", but `encode` and `build_sized` draw the old view by the new package's pass, target and texture lists. A new package with one more pass or target indexes past the old arrays and panics; with equal counts the bindings can be wrong.
- Fix: store the package that built the view in the view (`Arc<Package>`) and draw from it. Add a reload test with that package. S

## APP1-08. Local audio adapts about three times slower than the constants say

- P3, bug, size S
- Where: `src/pipeline.rs:102`, `src/pipeline.rs:164`, `engine/core/src/feed.rs:147`, `wallpaper/wallpaper.js:239`
- Problem: AGC attack, release and the beat floor were converted from per-frame values at 30 Hz to per-tick values at 100 Hz. System audio still delivers about 30 spectra per second, and on ticks without one only `relax` runs, which leaves gain and floor alone. The conversion is therefore applied to an input that still arrives at 30 Hz, and gain follows a quiet or loud track about three times slower than `DESIGN.md` describes. The station, at 100 Hz, behaves as designed, so the same music looks different by source.
- Fix: scale the rates by the ticks passed since the last frame, then re-bless the spectrum fixture. S

## APP1-09. A healthy release can be rolled back and rejected forever after three short runs

- P3, bug, size S
- Where: `engine/core/src/update.rs:16`, `engine/core/src/update.rs:178`, `engine/core/src/update.rs:605`
- Problem: probation counts starts, not failures. If the PC is rebooted, or the user signs out, before ten minutes of uptime on three runs in a row after an update, the next start restores the old exe and writes the version to `rejected.json`. That version is never installed again.
- Fix: write a clean-exit mark on session end or an orderly stop and do not count that start. S

## APP1-10. The scene runs in slow motion at low frame rates

- P3, bug, size S
- Where: `engine/core/src/feed.rs:209`, `engine/core/src/feed.rs:221`, `engine/core/src/config.rs:273`
- Problem: `Clock::advance` runs at most 12 steps of 10 ms per frame and drops the rest, while the config accepts `fps` and `idle_fps` from 1. Below 9 fps time is lost: at 5 fps the scene runs at 60% speed. Below 4 fps the gap exceeds 0.25 s and only one step runs per frame. This breaks the "display rate never changes musical time" rule in `DESIGN.md`.
- Fix: raise the minimum of both settings to 9, or derive the step limit from the configured rate. S

## APP1-11. Windows `install` does not remove the lock screen task when it is turned off

- P3, bug, size S
- Where: `engine/core/src/install.rs:463`, `engine/src/main.rs:144`
- Problem: with `lockscreen.enabled = false` or `--no-lockscreen`, `install` skips registering the task but leaves one from an earlier install. `lock_once` does not look at `lockscreen.enabled`, so the old task keeps replacing the lock screen image.
- Fix: delete the task in the `else` branch. S

## APP1-12. `install` ignores a broken config and reports success

- P3, bug, size S
- Where: `engine/src/main.rs:329`
- Problem: `Config::load(&path).unwrap_or_default()` hides a parse error. With a typo in `engine.toml` (unknown keys are errors) the tasks are registered from default values. The wallpaper then fails on the same file at every start, and the task retries each minute.
- Fix: use defaults only when the file does not exist and return any other error. S

## APP1-13. Windows `uninstall` can leave the program on disk and still say "uninstalled"

- P3, bug, size S
- Where: `engine/core/src/install.rs:492`
- Problem: it sends `/End` and deletes the folder at once, without `stop_installed`, which waits for the processes and kills leftovers. A running exe cannot be deleted, and the error is dropped by `.ok()`. After a self-update the process is no longer the one the task started, so `/End` may not stop it. When run from the installed exe, the only copy most users have, deletion is skipped without a message.
- Fix: call `stop_installed`, report what could not be removed, and tell the user to delete the folder when running from it. S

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

## APP1-20. The old Windows host `native/` is replaced by the engine but still kept, without CI

- P3, dead-code, size S
- Where: `native/`, `Cargo.toml`, `README.md`
- Problem: `native/` is a separate Cargo project with its own lock file and wgpu 24, while the engine uses wgpu 31. No CI unit builds it, although changes under it trigger the `bulb` unit, which does not compile it. The engine now has its own WASAPI capture, now playing and window host. It will break silently on the next core change and keeps old dependency versions in the repository.
- Fix: delete `native/`, its README rows and the unit path; if it is still needed, add a compile check. S

## APP1-21. The engine log always says version 0.1.0

- P3, bug, size S
- Where: `engine/src/main.rs:230`, `engine/BUILD.bazel:8`
- Problem: the start line prints `CARGO_PKG_VERSION`, a constant in the build file, while releases get their version in CI. After an update or a rollback the log does not show which release is running.
- Fix: print the version from `release.json` next to the exe and "dev" when its hash does not match. S

## APP1-22. README and code notes disagree with the code in three places

- P3, docs, size S
- Where: `README.md:107`, `engine/README.md:183`, `README.md:7`
- Problem: the core README says the eight strongest trails go to the shader; the code sends the seven most recent (`HIT_SLOTS`), as `DESIGN.md` says. The engine README points to `audio/parity.rs`, which does not exist; the file is `wallpapers/bulb/src/parity.rs`. The build table omits the `bulb-engine-windows` unit, the one that publishes the exe.
- Fix: correct the three places. S
