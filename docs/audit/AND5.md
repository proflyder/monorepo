# AND5. Android: app, music, calls, push

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are shortened: `A/` is `projects/mobile/android/`, `K/` is
`packages/kotlin/core/src/main/kotlin/dev/proflyder/home/core/`. For Kotlin files under `A/` the
source root and package directories are left out; every file name is unique in the module.

## AND5-01. Hanging up and closing the call screen while the call is dialing still rings the station

- P2, bug, size M
- Where: `A/features/call/impl CallManager.kt:78-93`, `CallManager.kt:115`, `CallManager.kt:238`, `CallViewModel.kt` (`open`, `hangupOrClose`)
- Problem: `dial()` notices a hangup only by checking `phase == ENDED`. If the user hangs up and then taps Close (or Call again) before `listEndpoints`, `registerEndpoint` and `startCall` have returned, `dismissEnded()` resets the phase to `IDLE`, so `dial()` goes on, starts the call on the server and sets the state to `RINGING`. The watch stream was already cancelled by the hangup, so this call never connects: the phone shows a live call and runs the microphone service until the 60 s watchdog or another hangup. A redial waits on the mutex, then `startSession()` sees a live call and returns, so the user gets the same dead call.
- Fix: keep the dial job and cancel it on hangup, sending `hangup` for a call id that arrives late; or give each session a generation number and compare it after every suspension. Extend the test with `dismissEnded()` before the gate opens. M

## AND5-02. Tapping a Secrets notification on a cold start opens the app without opening the secret

- P2, bug, size M
- Where: `A/core/navigation DeepLinkResolver.kt:15-20`, `A/core/navigation NotificationTargets.kt:14`, `A/app MainActivity.kt:102`
- Problem: `MainActivity.onCreate` resolves the link once, against the current access state. In a new process that state is `Unknown`, `owner` is then false, and an owner-only target (Secrets, Assistant) resolves to null. `PushDeepLinkSource` has already removed the extras, and nothing retries when `/v1/me` answers, so the link is lost.
- Fix: keep an owner-only link pending while access is `Unknown` and resolve it on the first `Ready` state. M

## AND5-03. A new ordinary notification replaces the previous unread one

- P2, bug, size S
- Where: `A/features/push/impl PushNotifier.kt:40`, `PushNotifier.kt:129`
- Problem: every ordinary push is posted with `NOTIFY_ID = 71`. If an alert arrives and then a reminder or chat message, the alert disappears from the shade unread and stays only in the app's history. The single `REQUEST_OPEN` request code also means only one tap target can exist.
- Fix: post with `notificationId` as the tag and give each `PendingIntent` a distinct request code or data URI; consider a group summary. S

## AND5-04. A failed push registration is not retried

- P2, bug, size M
- Where: `A/features/push/impl HomePushRegistrar.kt` (`start`, `wanted`, `registerLocked`), `PushRegistrationPolicy.kt` (`isDue`), `A/README.md:922`
- Problem: `wanted().collectLatest` calls the server once per distinct token, version and server. If that request fails, for example because the VPN is not up yet when the app opens, nothing tries again until the process restarts, one of these values changes, or the user presses the button in settings. After an FCM token rotation the server keeps the old token and pushes do not arrive. The 24-hour refresh described in the README has the same limit: `isDue` runs only when the flow emits, so a long-lived process never refreshes.
- Fix: retry with the existing `Backoff` while the request is due, and re-evaluate on return to the foreground. M

## AND5-05. Find-phone crashes the app when Android refuses the foreground service

- P2, bug, size S
- Where: `A/features/push/impl FindPhoneController.kt:36`, `PushInbox.kt:45`
- Problem: `startForegroundService` is called without a guard. On Android 12+ FCM can downgrade a high-priority message, and the app then has no background start exemption, so the call throws `ForegroundServiceStartNotAllowedException` in `onMessageReceived`. The process crashes and the phone neither rings nor shows a notification, although the settings screen says the notification about the request still arrives.
- Fix: use `runCatching`, and on failure reset the state and post the find notification directly with its full-screen intent. S

## AND5-06. An old find-phone request rings when the phone comes back online

- P2, bug, size S
- Where: `solutions/phone-push/crates/phone-push/src/fcm.rs:144-150`, `A/features/push/impl FindPhoneController.kt:55-71`
- Problem: the find message is sent without `android.ttl`, so FCM may store it for its default of four weeks, and the payload has no send time. A phone that was off or offline when the request was made rings at full alarm volume hours later. The client's `isExpired` and `remainingMillis` look like a guard, but production code never calls them.
- Fix: send `"ttl": "60s"` for find messages, or include the send time and check it on receipt. Remove the two helpers if they stay unused. S

## AND5-07. Music state freezes when `/v1/player` takes longer than a second

- P2, bug, size S
- Where: `A/features/music/impl PollingMusicPlayer.kt` (`init`, `ticksEvery`)
- Problem: `merge(ticks, requests).mapLatest { load() }` cancels the running request on every tick. In the foreground with a playing or paused track the tick is 1 s, so on a slow mobile or VPN link each request is cancelled before it finishes. The track, volume and position stop updating, and no failure is recorded, so the player never shows that it is offline.
- Fix: collect sequentially with `conflate()` instead of `mapLatest`; add a test with a 1.5 s response. S

## AND5-08. The audio route of one call leaks into the next

- P2, bug, size S
- Where: `A/features/call/impl AndroidCallAudioController.kt` (`stop`, `refresh`, `applyThroughAudioManager`)
- Problem: `stop()` clears the system route but leaves `selected` unchanged. On Android 13 and older, or when Telecom refused the call, a call made after one on the speaker shows "Speaker" while the sound comes from the earpiece, and the proximity lock stays off because it depends on `selected`. On API 26-30 `startBluetoothSco()` is also never followed by `stopBluetoothSco()`, neither on a route change nor at the end of the call.
- Fix: reset the state to the default in `stop()`, and stop SCO when leaving the Bluetooth route and in `stop()`. S

## AND5-09. Closing WebRTC media races with signalling on another thread

- P2, bug, size M
- Where: `A/features/call/impl CallManager.kt:63-67`, `CallManager.kt:249-269`, `CallMediaLink.kt:34`, `WebRtcCallMedia.kt` (`close`, `setRemoteAnswer`, `addRemoteCandidate`)
- Problem: watch events run under the mutex on the app scope (`Dispatchers.Default`), but `hangup()`, the watchdog and media failures call `media.close()` without it. A hangup while an offer, answer or candidate is being applied can dispose the native `PeerConnection` after the other thread has read the reference. That can fail with an exception or a native crash.
- Evidence: plausible. The unsynchronised access is confirmed, and `media` and `peerConnection` are plain fields; no crash was reproduced.
- Fix: run every state change of the session under the mutex, or on a single-threaded dispatcher. The fix for AND5-01 can include this. M

## AND5-10. The app does not resynchronise a call after the watch stream reconnects

- P3, bug, size M
- Where: `A/core/network/impl ConnectIntercomClient.kt` (`watch`), `A/features/call/impl CallManager.kt:59`
- Problem: the server does not replay events, and it ends a call when an endpoint's last watch stream closes. The client reconnects silently and never reads the call state, so after a short network drop while ringing it shows "Ringing" until the 60 s watchdog, although the server ended the call.
- Fix: call `GetCall` for the current call id after each reconnect and apply the result. M

## AND5-11. Artwork that failed to load once stays missing for the whole track

- P3, bug, size S
- Where: `A/features/music/impl PollingMusicPlayer.kt` (`artwork`, `loadArtwork`)
- Problem: the artwork loads once per version, and a failure becomes null. One timeout leaves the player, mini player and media notification without a cover until the track changes.
- Fix: retry with `Backoff` while the version is unchanged. S

## AND5-12. A phone without the `home` module keeps polling the player

- P3, bug, size S
- Where: `A/features/music/impl PollingMusicPlayer.kt` (`init`), `A/core/access AppAccessSession.kt` (`moduleForbidden`)
- Problem: the Music tab is gated by `AppModule.HOME`, but the poller is not. With a token that lacks the module the app requests `/v1/player` every 5 s in the foreground, gets 403, and each 403 also refreshes `/v1/me`.
- Fix: include `access.state.allows(AppModule.HOME)` in the flow that selects the poll period. S

## AND5-13. The media session and notification are rebuilt on every poll

- P3, performance, size M
- Where: `A/features/music/impl StationMediaControls.kt` (`snapshots`), `MediaSessionOwner.kt` (`renderOnMain`), `ArtworkView.kt:8`
- Problem: each successful poll writes a new `anchoredAtNanos`, so `distinctUntilChanged()` never drops a snapshot. While a track plays, the app posts the notification and the metadata with the full bitmap every second. Separately, the mini player and full player decode the cover on the main thread, and each consumer decodes its own copy.
- Fix: compare snapshots without the anchor and republish the position only when it drifts from the extrapolated value; decode once in the background and share the bitmap. M

## AND5-14. Every call leaves a WebRTC audio module unreleased

- P3, bug, size S
- Where: `A/features/call/impl WebRtcCallMedia.kt` (`buildPeerConnectionFactory`, `close`)
- Problem: `buildPeerConnectionFactory` creates a `JavaAudioDeviceModule` and drops the reference. The creator owns it and must call `release()`; disposing the factory does not do that, so native memory grows with each call.
- Evidence: plausible: the missing `release()` is confirmed, the size of the leak was not measured.
- Fix: keep the module with the media object and release it after `factory.dispose()`. S

## AND5-15. Mini player buttons fail silently

- P3, bug, size S
- Where: `A/features/music/impl MiniPlayerViewModel.kt` (`send`)
- Problem: the result of `player.send` is ignored. When the command fails, the button switches optimistically and then switches back after the next poll, with no message.
- Fix: emit the failure as an event and show the app's usual notice. S

## AND5-16. A restored activity may open its old notification link again

- P3, bug, size S
- Where: `A/app MainActivity.kt:102`
- Problem: `onCreate` opens the link even when `savedInstanceState` is present. Removing the extras changes only the process's copy of the intent, so after Android kills and restores the process the original extras return and the old link replaces the screen the user was on.
- Evidence: plausible. `IntentToken` is stored in preferences, so the old token still matches; the restore was not run on a device.
- Fix: open the link in `onCreate` only when `savedInstanceState` is null, once pending links from AND5-02 are saved. S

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

## AND5-24. `FindPhoneTimingTest` never runs

- P3, tests, size S
- Where: `A/features/push/impl/BUILD.bazel:50`, `A/features/push/impl AllPushImplTests.kt:107`
- Problem: Bazel runs only the classes listed in `test_classes`. This class shares a file with the listed `PushPayloadsTest`, but is in neither the list nor a suite, so its two tests are compiled and never executed.
- Fix: delete the class together with the unused helpers (AND5-06), or add it to the list. A check that every `*Test` class is listed would prevent the next case. S
