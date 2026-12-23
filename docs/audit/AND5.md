# AND5. Android: app, music, calls, push

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are shortened: `A/` is `projects/mobile/android/`, `K/` is
`packages/kotlin/core/src/main/kotlin/dev/proflyder/home/core/`. For Kotlin files under `A/` the
source root and package directories are left out; every file name is unique in the module.

## AND5-10. The app does not resynchronise a call after the watch stream reconnects

- P3, bug, size M
- Where: `A/core/network/impl ConnectIntercomClient.kt` (`watch`), `A/features/call/impl CallManager.kt:59`
- Problem: the server does not replay events, and it ends a call when an endpoint's last watch stream closes. The client reconnects silently and never reads the call state, so after a short network drop while ringing it shows "Ringing" until the 60 s watchdog, although the server ended the call.
- Fix: call `GetCall` for the current call id after each reconnect and apply the result. `IntercomClient` in `A/core/network` has neither `GetCall` nor a sign that the stream reconnected, so start there: add both, then handle the event in `CallManager.onWatchEvent`. M

## AND5-18. The ABI check passes for an APK with no native libraries

- P3, tests, size S
- Where: `platform/android/apk_abi_test.sh:5-8`
- Problem: an empty `lib/` prints a message and exits 0. The app needs native code for WebRTC calls and WireGuard, so a packaging error that drops all of it passes this gate and fails only at runtime.
- Fix: fail on an empty list and require the expected library names. S

## AND5-21. One-off data cleanups still run on every start

- P3, workaround, size S
- Where: `A/features/push/impl LegacyNotificationHistoryCleanup.kt`, `DataStorePushRegistrationStore.kt` (`forgetManualName`)
- Problem: two migrations that remove old preference keys run a DataStore edit on every process start and have no end date.
- Fix: delete both, with the note in `A/README.md`, once the owner confirms that every installed phone has started a build with them. S
