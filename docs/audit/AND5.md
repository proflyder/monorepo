# AND5. Android: app, music, calls, push

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are shortened: `A/` is `projects/mobile/android/`, `K/` is
`packages/kotlin/core/src/main/kotlin/dev/proflyder/home/core/`. For Kotlin files under `A/` the
source root and package directories are left out; every file name is unique in the module.

## AND5-10. The app does not resynchronise a call after the watch stream reconnects

- P3, bug, size M
- Where: `A/core/network/impl ConnectIntercomClient.kt` (`watch`), `A/features/call/impl CallManager.kt:59`
- Problem: the server does not replay events, and it ends a call when an endpoint's last watch stream closes. The client reconnects silently and never reads the call state, so after a short network drop while ringing it shows "Ringing" until the 60 s watchdog, although the server ended the call.
- Fix: call `GetCall` for the current call id after each reconnect and apply the result. M

## AND5-14. Every call leaves a WebRTC audio module unreleased

- P3, bug, size S
- Where: `A/features/call/impl WebRtcCallMedia.kt` (`buildPeerConnectionFactory`, `close`)
- Problem: `buildPeerConnectionFactory` creates a `JavaAudioDeviceModule` and drops the reference. The creator owns it and must call `release()`; disposing the factory does not do that, so native memory grows with each call.
- Evidence: plausible: the missing `release()` is confirmed, the size of the leak was not measured.
- Fix: keep the module with the media object and release it after `factory.dispose()`. S

## AND5-18. The ABI check passes for an APK with no native libraries

- P3, tests, size S
- Where: `platform/android/apk_abi_test.sh:5-8`
- Problem: an empty `lib/` prints a message and exits 0. The app needs native code for WebRTC calls and WireGuard, so a packaging error that drops all of it passes this gate and fails only at runtime.
- Fix: fail on an empty list and require the expected library names. S

## AND5-20. Unused code in the shared core, push, call and music

- P3, dead-code, size S
- Where: `K/nav/TabRouteStack.kt:18`, `K/endpoint/ServerEndpoint.kt:37`, `K/time/TimeText.kt:33-59`, `K/time/TimeText.kt:103-113`, `K/time/DurationText.kt:86`, `K/operation/IdempotentRequestKey.kt:38`, `A/features/push/api PushModels.kt:11`, `A/features/push/impl PushDeepLinkSource.kt` (`fromTray`), `A/features/call/impl CallTelecomBridge.kt:25`, `A/features/music/impl BulbTimeline.kt:62`, `MusicUiMapping.kt:51`
- Problem: only tests use `resetTab`, `rpcUrl`, `parseTime`, `parseDate`, `parseDateInFuture`, `asLocalTime`, `Weekdays.parse`, `Weekdays.toIsoString`, `DurationText.describe`, `pendingOrNull`, `liveTicks` and the four-argument `musicUiState`. Nothing uses `EXTRA_FIND` or `endpointTypes`. The `fromTray` branch needs an intent with both the app token and the raw FCM key, and nothing creates one.
- Fix: delete them together with the tests that cover only them. S

## AND5-21. One-off data cleanups still run on every start

- P3, workaround, size S
- Where: `A/features/push/impl LegacyNotificationHistoryCleanup.kt`, `DataStorePushRegistrationStore.kt:42`, `DataStorePushRegistrationStore.kt:64-67`
- Problem: two migrations that remove old preference keys run a DataStore edit on every process start and have no end date. The first runs in a bare `scope.launch`, so an `IOException` from the disk is uncaught and crashes the app; the second handles it.
- Fix: delete both once every installed phone runs a newer build. S

## AND5-22. The Android README contradicts the build and the code

- P3, docs, size S
- Where: `A/README.md:101`, `A/README.md:236`, `A/README.md:256`, `A/README.md:376`, `A/README.md:584`, `A/README.md:826`
- Problem: line 584 says backup and device transfer are disabled, but the manifest sets `allowBackup="true"` and line 454 describes Auto Backup. Lines 236 and 256 put Lint, detekt and tests in the `android-app` job, but `platform/ci/units.mjs` has three units: `android-app`, `android-app-tests` and `android-app-lint`. Line 376 uses `firebase-tools@15.34.2`, and `distribute.sh:4` pins 15.37.0. Line 101 gives a 1 s poll only while playing, but a paused track is polled at 1 s too. Line 826 points to `Paged lists` "below", which is at line 611.
- Fix: correct the six lines, and refer to the version in `distribute.sh` instead of repeating it. S

## AND5-23. Cutting a name by UTF-8 bytes can split an emoji

- P3, bug, size S
- Where: `K/text/Utf8Limit.kt:3-10`
- Problem: `takeUtf8Bytes` drops one UTF-16 unit at a time. If the limit falls inside a surrogate pair, the result ends with half of it, which encodes as `?`. A long device name with an emoji at the limit is sent with a stray character.
- Fix: step back one more unit when the last character is a high surrogate. S
