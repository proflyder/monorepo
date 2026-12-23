# AND1. Android core

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `projects/mobile/android/`. `NET` is `core/network/impl/src/main/kotlin/dev/proflyder/home/core/network`, and `DATA` is `core/data/src/main/kotlin/dev/proflyder/home/core/data`.

## AND1-01. A cancelled stream keeps its socket until the server sends something

- P2, bug, size S
- Where: `NET/Streams.kt:34`, `NET/ConnectionInterceptor.kt:27`, `NET/MotionClient.kt:23,32`, `README.md:141`
- Problem: `readStream` cancels the OkHttp call from `job.invokeOnCompletion`, which fires when the job completes, not when it starts cancelling. The coroutine is blocked in a socket read with no read timeout, so it cannot complete. Leaving chat or a call, or switching the assistant instance, waits for the next bytes (chat sends a keepalive every 15 s), and on a dead connection the IO thread and socket stay occupied. The 4 s silence limit of `MotionClient` has the same problem: when the station goes silent on an open connection, the stream is neither dropped nor reconnected, although the README says it is.
- Fix: cancel the call when cancellation starts, for example from a child coroutine that does `awaitCancellation()` with `finally { cancel() }`, and add a test with a silent real socket. S.

## AND1-02. If the first `/v1/me` fails, the owner's sections stay hidden

- P2, bug, size S
- Where: `core/access/src/main/kotlin/dev/proflyder/home/core/access/AppAccessSession.kt:69-76,112-116`, `core/access/src/main/kotlin/dev/proflyder/home/core/access/AppAccessState.kt:17,28,31`, `NET/AccessClient.kt:56`, `features/system/impl/src/main/kotlin/dev/proflyder/home/feature/system/presentation/SystemViewModel.kt:55`
- Problem: `load` ignores a failure and nothing schedules another attempt. When the app starts offline or before the VPN is up, the state stays `Unknown`, and Access, Secrets and Assistant are missing from System even after the network returns. The only screen that calls `refresh()` by hand is Access, which is one of the hidden ones. Recovery needs a token change, a `module_forbidden` answer, or a return after at least 5 minutes in background.
- Fix: retry with `Backoff` while the state is `Unknown` and a token exists, refresh when the endpoint changes, and mark `/v1/me` `@Idempotent`. S.

## AND1-03. Commands can be sent twice when a pooled connection dies

- P2, bug, size S
- Where: `NET/HomeHttp.kt:65`, `NET/NetworkBindings.kt:28`, `README.md:671`
- Problem: every non-streaming client sets `retryOnConnectionFailure(true)`. If a reused connection closes after the server has read a POST but before it answers, OkHttp sends the POST again. The README says only `@Idempotent` calls are retried. A player "next" or a play/pause toggle can therefore run twice, and calls without an idempotency key (create chat session, create access token) can create two objects.
- Fix: turn the flag off and leave retries to the `@Idempotent` layer, or make writes one-shot bodies. Test with a warmed connection and an exact count of 1. S.

## AND1-04. A change signalled during a running fetch is lost

- P2, bug, size S
- Where: `DATA/EntityStore.kt:51`, `DATA/Paging.kt:83,90`
- Problem: a SOFT refresh returns at once if a sync is active, and `Reload` and `Refresh` are ignored while the list is loading. The running request may have read the server state before the change, so its older answer is final. Timers are affected on every change, because they have no single-entity fetch. Alarms, reminders and scenarios are affected on `Stale` or when the single fetch fails. For notification history, `clear()` during a reload drops its own refresh, so cleared entries can stay on screen.
- Fix: remember that a refresh was requested while loading and run one more fetch when the current one ends. S.

## AND1-05. Time and date pickers lose their result after rotation

- P2, bug, size M
- Where: `core/ui/src/main/kotlin/dev/proflyder/home/core/ui/Pickers.kt:13-37`, `features/alarms/impl/src/main/kotlin/dev/proflyder/home/feature/alarms/presentation/AlarmEditorFragment.kt:105,108`, `features/reminders/impl/src/main/kotlin/dev/proflyder/home/feature/reminders/presentation/ReminderEditorFragment.kt:52,55`
- Problem: the result goes through a listener added to the picker instance. When the activity is recreated with the picker open (rotation, dark mode switch, process death), the fragment manager restores the picker without that listener. OK then closes the dialog and the chosen time or date is dropped without a message. Scenario forms use the same helpers.
- Fix: deliver the value through `ResultKey` / the Fragment Result API as the other sheets do, or re-attach the listener by tag in `onCreate`. M.

## AND1-06. Secret paths with `@` or `+` go to the wrong URL

- P2, bug, size S
- Where: `NET/ConnectionInterceptor.kt:46`, `NET/SecretsClient.kt:320`
- Problem: the interceptor passes an already encoded path to `addPathSegments`, which encodes `%` again. The secrets gateway accepts `@` and `+` in a path (`solutions/secrets-gateway/crates/secrets-gateway/src/path.rs:48`). The app sends `%2540` or `%252B` for them, so metadata, reveal, update and delete ask for a path that does not exist. Any other id that needs encoding breaks in the same way.
- Fix: use `addEncodedPathSegments` and add a test with `@` and `+`. S.

## AND1-07. A reload keeps entries that the server no longer has

- P3, bug, size S
- Where: `DATA/Paging.kt:123-131`
- Problem: `merge` always keeps old items that are missing from the first page, even when `next == null` and that page is the whole list. If the server drops the device record, its history goes too, and the repository maps `device_required` to an empty page. After the next `Reload` the old notifications still show, until a pull to refresh.
- Fix: replace the list when `page.next == null`. S.

## AND1-08. Scrolling a one-page list loads the first page again

- P3, performance, size S
- Where: `DATA/Paging.kt:112-116`
- Problem: `reset` sets `append = Idle` even when there is no next page, so the first scroll near the end sends a request with a null cursor. Any history of 20 entries or fewer pays for this request after each full refresh.
- Fix: set `append = page.endState()`, as `merge` already does in effect. S.

## AND1-09. `PagedList.dispatch` can overwrite a page that has just loaded

- P3, bug, size S
- Where: `DATA/Paging.kt:160-166`
- Problem: the new state is computed under the lock but written outside it. A page applied in between, on another thread, is overwritten by the older state. The page is lost and `append` stays `Loading`, so no more pages load until a full refresh.
- Fix: assign `mutable.value` inside `synchronized(lock)`. S.

## AND1-10. The intercom stream checks the wrong end-of-stream flag

- P3, bug, size S
- Where: `NET/ConnectIntercomClient.kt:55-57,81`
- Problem: `FLAG_END_STREAM` is `0x01`, which means "compressed" in the Connect protocol. End of stream is `0x02`. When the server ends the stream with an error, for example "watch stream lagged; reconnect and resynchronize", the client parses that frame as an event, ignores it and reconnects without re-reading the call. A state change lost at that moment stays lost. The same `reconnecting` predicate also retries 401 and 403, unlike the chat streams.
- Fix: use `0x02`, turn an error in the end frame into an exception, call `GetCall` after a reconnect, and exclude `StreamUnauthorizedException`. S.

## AND1-11. Reconnect delay never resets after a healthy connection

- P3, bug, size S
- Where: `core/runtime/src/main/kotlin/dev/proflyder/home/core/runtime/Backoff.kt:47-52`
- Problem: `failures` goes back to 0 only when a stream ends without an exception. A stream that worked for hours and then broke counts as one more failure in a row. After about five breaks in one screen session, each later break of chat, the session list, motion or intercom waits 30 s instead of 1 s.
- Fix: reset the counter when the upstream emits a value. S.

## AND1-12. Saving a token or a theme can wait forever

- P3, bug, size S
- Where: `core/settings/src/main/kotlin/dev/proflyder/home/core/settings/StoredTokenSource.kt:38-53`, `core/theme/src/main/kotlin/dev/proflyder/home/core/theme/AppearanceController.kt` (`selectTheme`, `selectMode`, `persist`)
- Problem: `write` waits until the state shows the new token. The state flow ends for good after one read `IOException`, because `catch` emits an empty value and completes, so a later successful write never returns. The same happens if the Keystore cannot decrypt the value just written. In `AppearanceController`, `persist` ignores a failed write and `state.first` then waits for a value that will not come.
- Fix: retry the read instead of completing the flow, return the write failure from `persist`, and return a storage error when the stored token is `UNREADABLE`. S.

## AND1-13. The device id is read with `runBlocking` and a failure is kept for the whole process

- P3, workaround, size S
- Where: `NET/DeviceOriginInterceptor.kt:9`, `README.md:719`
- Problem: the interceptor blocks an OkHttp thread on DataStore, while the README says there is no `runBlocking` in core. The `lazy` value also stores `null` after one failed read. From then on requests carry no `Home-Device-Id`, and the phone gets sync pushes for its own changes until the process restarts.
- Fix: resolve the id in a suspending step before the call, next to `RouteGate.await()`, and do not cache a failure. S.

## AND1-14. Some read requests do not get the connection retry

- P3, bug, size S
- Where: `NET/AccessClient.kt:59`, `NET/SecretsClient.kt:160,164,168`, `NET/NotificationHistory.kt:52-59`
- Problem: these GETs have no `@Idempotent`, unlike the reads in chat, assistant, player and system. Right after resume or a network switch, the secrets catalog, access tokens and notification history can show "offline" while other screens recover by themselves.
- Fix: annotate them. S.

## AND1-15. Remote Config is read on the main thread at start

- P3, performance, size S
- Where: `core/remoteconfig/src/main/kotlin/dev/proflyder/home/core/remoteconfig/FirebaseRemoteConnectionSource.kt` (`start`, `publishCached`), `app/src/main/kotlin/dev/proflyder/home/HomeApplication.kt:28`
- Problem: `HomeApplication` calls `start()` for every startable, and this one calls `remoteConfig.getString` synchronously. The SDK may wait for its cache file at that point and delay the first frame on slow storage.
- Evidence: plausible. The call path is confirmed by reading; the SDK wait was not measured, a startup trace on a phone is missing.
- Fix: move `publishCached()` into the `scope.launch` block, before `awaitActive()`. S.

## AND1-16. Unused code in core

- P3, dead-code, size M
- Where: `core/runtime/src/main/kotlin/dev/proflyder/home/core/runtime/Backoff.kt:36`, `DATA/EntityStore.kt:61`, `DATA/Paging.kt:39,47`, `DATA/Refresh.kt:31`, `core/presentation/src/main/kotlin/dev/proflyder/home/core/presentation/ListRefresher.kt:9`, `core/designsystem/src/main/kotlin/dev/proflyder/home/core/designsystem/ChoiceChips.kt`, `core/model/src/main/kotlin/dev/proflyder/home/core/model/Analytics.kt:20`
- Problem: no production code uses these.
  - Never referenced: `bindChoices` and `Choice` with `ds_choice_chip.xml`, `NoOpAnalyticsTracker`, `isInitialLoading`, `isSecretsConfigured`, `MAX_SPEAK_CHARS`, `KeystoreTokenCipher.deleteKey`, `refreshSticky`, `removeStickyHeaderListener`, `IntercomJson.parseEndpoint`, `parseCall`, `parseWatchEvent` and `parseIceServers`, `SchedulerStatusResponseDto`, and the theme attributes `homePopupStrokeWidth` and `homePopupCornerRadius`.
  - Used only by tests: `retryWithBackoff`, `EntityStore.replaceAll`, `valueOr`, `ListRefresher`, `eventsOf`, `validatedForStorage`, `parseControlCatalog`, `ScenarioJson.parseScenario`, `SchedulerJson.parseSchedule` and `parseTimer`, `ServerClock.isSynced` and `offsetSeconds`.
  - `PagingAction.Refresh.mode` is passed by every caller and never read.
- Fix: delete them; tests that use `replaceAll` or the parsers should go through the public path. M.

## AND1-17. detekt skips the tests of eight modules

- P3, tests, size S
- Where: `BUILD.bazel:5-35`
- Problem: `DETEKT_TEST_TARGETS` is a hand-kept copy of the list in `android_tests` and lacks the tests of `core/presentation`, `core/runtime`, and `features/{reminders,assistant,secrets,time,timers,vpn}/impl`. The test rules do not apply there.
- Fix: build both targets from one list and move that JSON to a fixture. S.
- Also reported as: AND5-17

## AND1-19. README statements that contradict the code

- P3, docs, size S
- Where: `README.md:376`, `README.md:584-585`, `README.md:1039-1043`
- Problem:
  - Line 376 names `firebase-tools@15.34.2`; `distribute.sh:4` uses 15.37.0.
  - Lines 584-585 say backup and device transfer are disabled. The manifest has `allowBackup="true"` with rules for both, and the section at line 454 describes them as working.
  - Lines 1039-1043 describe entries stored on the phone with `NotificationHistoryEntry.read` and an upgrade path for old entries. That class does not exist, and history has moved to the scheduler (decision 67).
- Problem: 
- Fix: correct the three places, and point to `distribute.sh` for the version. S.
