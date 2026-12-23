# AND4. Android: VPN, secrets, settings

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `projects/mobile/android/` unless they start at the
repository root. `K` stands for `src/main/kotlin/dev/proflyder/home/feature`.

## AND4-01. When Android stops the WireGuard service, the app keeps showing "Connected" and never reconnects

- P2, bug, size S
- Where: `features/vpn/impl/K/vpn/transport/wireguard/WireGuardTransport.kt:94`, `features/vpn/impl/K/vpn/transport/wireguard/WireGuardTransport.kt:109`, `features/vpn/impl/K/vpn/tunnel/ChainVpnController.kt:205`
- Problem: Turning the VPN off in system settings, or starting another VPN app, destroys the `VpnService`. The library reports this through `Tunnel.onStateChange(DOWN)`, but `HomeTunnel.onStateChange` is `Unit`, `running` changes only in our own `up()`/`down()`, and the status flow stops polling after the first handshake. The screen, tile, toolbar and foreground notification then stay "Connected", and auto-connect stays idle with `TUNNEL_ACTIVE` until the user toggles the VPN off and on.
- Evidence: confirmed by reading, including the `GoBackend.VpnService.onDestroy` source of the pinned `tunnel:1.0.20230706`. The status flow has no other path to `Down`. Plausible extra trigger, not checked: `restart()` calls `down()` (asynchronous `stopSelf`) and then `up()` at once, so a late `onDestroy` could kill the new tunnel just as silently.
- Fix: set `running.value = false` from `onStateChange(DOWN)`, and add a controller test where the transport goes down by itself. S.

## AND4-02. The WireGuard private key is replaced before the server accepts it, so a failed reissue breaks the VPN permanently

- P2, bug, size M
- Where: `features/vpn/impl/K/vpn/data/RemoteVpnProfiles.kt:79`, `features/vpn/impl/K/vpn/data/RemoteVpnProfiles.kt:69`, `features/vpn/impl/K/vpn/data/VpnKeyVault.kt:21`, `features/vpn/impl/K/vpn/transport/wireguard/WireGuardTransport.kt:82`
- Problem: "Reissue" calls `keys.rotate()`, which overwrites the stored key, and only then `api.register`. If the request fails, the old profile stays in DataStore next to a key the server does not know. After a process restart that profile is restored as `Ready`, `ensure()` returns it without registering, and every handshake fails, at home too, until the user presses "Reissue" again with the server reachable. `keyPair()` has the same effect: any `null` from decryption, including a transient Keystore error, silently creates a new unregistered key, although the README says transient errors keep the value.
- Fix: register a candidate key and save it together with the profile in one DataStore edit after success; generate a key only when none is stored or it is permanently undecryptable; store the public key with the profile and re-register on a mismatch. M.

## AND4-03. A disconnect while the tunnel is starting leaves the tunnel up and shows "Disconnected"

- P2, bug, size S
- Where: `features/vpn/impl/K/vpn/tunnel/ChainVpnController.kt:136`, `features/vpn/impl/K/vpn/tunnel/ChainVpnController.kt:164`, `features/vpn/impl/K/vpn/tunnel/ChainVpnController.kt:169`
- Problem: `active` is assigned only after `transport.up()` returns. If the user taps "Disconnect" during `up()`, `cancelAndJoin` waits for the blocking `setState(UP)` to finish, `withContext` then throws cancellation, `active` is still null, and `stop()` skips `down()`. The phone keeps routing through a tunnel that the app reports as off, and "Connect" followed by "Disconnect" is needed to stop it. The window is the service start plus endpoint DNS, which the library retries for up to about 10 s.
- Fix: record the active transport before calling `up()`, or call `down()` in a non-cancellable cleanup when `up()` is cancelled; add a fake whose `up()` suspends. S.

## AND4-04. Connecting without a ready profile blocks every request of the app for up to 20 s, including the request for that profile

- P2, bug, size M
- Where: `features/vpn/impl/K/vpn/connect/AutoConnectCoordinator.kt:127`, `features/vpn/impl/K/vpn/connect/HomeRoute.kt:20`, `core/network/impl/src/main/kotlin/dev/proflyder/home/core/network/OutcomeCallAdapterFactory.kt:59`
- Problem: `connectAndWait` sets the route to `CONNECTING` and waits for the `Connecting` state. Before that state the controller calls `profiles.ensure()`, whose HTTP call waits in `RouteGate` for the route to become `READY`, so the two wait for each other until the 20 s timeout. A toolbar connect after "Forget device", or after a failed profile request, therefore freezes all requests behind the "Connecting to home" banner. An immediate failure such as `NO_PROFILE` never passes through `Connecting` either, so it also holds the gate for the full 20 s.
- Fix: exempt the VPN profile call from the VPN route condition, and end the wait on the result of the launched command instead of on observing `Connecting`. M.

## AND4-05. A new WireGuard key is tried for 10 s, but the server applies it only within 30 s

- P2, bug, size S
- Where: `features/vpn/impl/K/vpn/presentation/VpnProfileActions.kt:19`, `features/vpn/impl/K/vpn/transport/wireguard/WireGuardTransport.kt:118`, `projects/home/proxmox/vpn/README.md:117`
- Problem: "Reissue" reconnects immediately after the scheduler stores the key, but `wg-peer-sync` copies peers to the VPN server every 30 s. When the next sync is more than 10 s away, the handshake times out, the tunnel is dropped and the user sees "WireGuard did not answer" with an OpenConnect offer, although the profile is valid. A first registration followed at once by a connect has the same race.
- Fix: allow a longer handshake timeout (above the sync period) for the first attempt with a newly registered key. S.

## AND4-06. The phone never refreshes a saved VPN profile, so server-side changes do not reach it

- P2, bug, size S
- Where: `features/vpn/impl/K/vpn/data/RemoteVpnProfiles.kt:50`, `features/vpn/impl/K/vpn/data/VpnProfileSync.kt:21`, `solutions/scheduler/crates/scheduler/src/api/vpn.rs:184`
- Problem: `VpnProfileSync` and every connect call `ensure()`, which returns the cached profile whenever it is `Ready`. A changed endpoint, server key, DNS or route list in the scheduler settings, or a peer deleted with its token, stays unknown to the phone. The VPN then stops working away from home until the user reissues the profile by hand.
- Fix: on activation with the server reachable, register the existing key again in the background and replace the cached profile; keep the cached one on failure. S.

## AND4-07. The fallback state shows a "Disconnect" button that connects

- P2, bug, size S
- Where: `features/vpn/impl/K/vpn/presentation/VpnFragment.kt:169`, `features/vpn/impl/K/vpn/presentation/VpnViewModel.kt:116`
- Problem: For `FallbackRequired`, `toggleText` returns "Disconnect", but `toggle()` checks only `isActive`, which is false in that state, and calls `commands.connect()`. The user who wants to dismiss the failed attempt starts another 10 s attempt and returns to the same state. The VPN screen has no way to leave it.
- Fix: decide the label and the action in one place, and send `disconnect()` for `FallbackRequired`. S.

## AND4-08. Biometric prompts crash on Android 9, and step-up also crashes on Android 10

- P2, bug, size S
- Where: `features/secrets/impl/K/secrets/presentation/BiometricSigning.kt:39`, `features/secrets/impl/K/secrets/presentation/DeviceAuth.kt:61`
- Problem: Before API 30, `BiometricPrompt.Builder.build()` throws `IllegalArgumentException` when there is neither a negative button nor permission to use the device credential. The step-up prompt sets neither on API 28-29, so confirming a reveal or a change crashes the app. The unlock prompt has the same gap on API 28 and crashes when the Secrets screen opens. README and decision 71 promise step-up from Android 9.
- Fix: set a negative button below API 30 where the device credential is not enabled, and test the builders with Robolectric on 28 and 29. S.

## AND4-09. "Remove stored token" does nothing visible and does not remove the token

- P2, bug, size S
- Where: `features/connection/impl/K/connection/presentation/ConnectionViewModel.kt:88`, `features/connection/impl/K/connection/presentation/ConnectionFragment.kt:35`
- Problem: The button only sets `clearTokenRequested`, which no view renders. The status still says "Token stored securely" and the token stays on the phone until the user also taps "Save and test connection" or pulls to refresh. A user who removes the token and leaves the screen believes it is gone; a user who pulls to refresh later deletes it unexpectedly.
- Fix: ask for confirmation, call `saveToken(TokenUpdate.Clear)` at once and show a notice; drop the flag. S.

## AND4-10. The update dialog closed with Back returns on the next state change or app start from background

- P2, bug, size S
- Where: `features/update/impl/K/update/presentation/UpdatePromptDialog.kt:16`, `features/update/impl/K/update/presentation/UpdatePromptContribution.kt:26`
- Problem: The dialog is cancellable but has no cancel listener, so Back or a tap outside closes the window while `promptVisible` stays true. `repeatOnLifecycle(STARTED)` collects the state again each time the activity restarts and shows the dialog again. During a download, the next progress event reopens it immediately.
- Fix: call `updates.dismissPrompt()` from `setOnCancelListener`. S.

## AND4-11. The update dialog keeps an old progress text under the final result

- P3, bug, size S
- Where: `features/update/impl/K/update/presentation/UpdatePromptContent.kt:45`, `features/update/impl/src/main/res/layout/dialog_update_prompt.xml`
- Problem: `renderProgress` hides only the progress bar in the final states. The `update_status` text is neither hidden nor cleared, so a manual check ends with "up to date" and the checking text still below it, and a failed download keeps its last percentage.
- Fix: show `updateStatus` only in the four progress phases, and test a transition on one binding. S.

## AND4-12. The VPN notification shows a connection time of 00:00 for the whole session

- P3, bug, size S
- Where: `features/vpn/impl/K/vpn/tunnel/VpnNotifications.kt:36`, `features/vpn/impl/K/vpn/tunnel/VpnStatusService.kt:63`
- Problem: The content text includes the elapsed time computed when the notification is built, but the notification is rebuilt only when the connection state changes. After connecting it stays at about "WireGuard · 00:00", next to the system chronometer that shows the real time.
- Fix: use a detail text without the duration in the notification; the chronometer already shows it. S.

## AND4-13. Rotating the phone while the enrollment key is being created leaves "Bind" disabled

- P3, bug, size M
- Where: `features/secrets/impl/K/secrets/presentation/SecretsDeviceFragment.kt:114`, `features/secrets/impl/K/secrets/presentation/SecretsDeviceViewModel.kt:109`
- Problem: Key generation runs in `viewLifecycleOwner.lifecycleScope`. If the view is destroyed meanwhile, the result is lost, but the `CreateKey` event is already consumed and the ViewModel survives. `keyReady` stays false, no error or retry button is shown, and the user has to leave the screen and open it again.
- Fix: run key creation in the ViewModel through an injected signer that uses the application context. M.

## AND4-14. The Secrets device screen hides its own loading indicator

- P3, bug, size S
- Where: `features/secrets/impl/K/secrets/presentation/SecretsDeviceFragment.kt:41`, `features/secrets/impl/K/secrets/presentation/SecretsDeviceFragment.kt:65`
- Problem: Two render slices set the visibility of the same progress view. On opening, the form slice shows it for `loading`, then the bind slice hides it because `busy` is false. The form is hidden while loading, so a slow server gives an empty screen.
- Fix: render the indicator from one slice, `loading || busy`. S.

## AND4-15. Starting without any network is reported as "Unknown" instead of "Offline"

- P3, bug, size S
- Where: `features/vpn/impl/K/vpn/environment/AndroidNetworkEnvironment.kt:90`
- Problem: `registerNetworkCallback` calls nothing when no network matches, and the flow sends no initial snapshot. In airplane mode the classifier never runs, the VPN screen says "Checking the network…" indefinitely, and a manual connect waits the full 10 s for the environment. `Offline` appears only after a network has been seen and lost.
- Fix: send a snapshot of the current networks after registration. S.

## AND4-16. "Forget device" away from home turns off the tunnel it needs for the request

- P3, bug, size S
- Where: `features/vpn/impl/K/vpn/presentation/VpnProfileActions.kt:24`, `features/vpn/impl/K/vpn/data/RemoteVpnProfiles.kt:61`
- Problem: `forget()` disconnects first and then asks the scheduler to delete the peer. The scheduler is reachable only from the LAN or the VPN, so away from home the request fails. The user ends up with an offline error, a disconnected VPN, and the key and certificate still on the phone.
- Fix: send the removal while the tunnel is up, then disconnect and clear local data. S.

## AND4-17. Editing a token from an older app removes modules that the app does not know

- P3, bug, size S
- Where: `features/access/impl/K/access/presentation/AccessViewModel.kt:149`, `core/model/src/main/kotlin/dev/proflyder/home/core/model/AccessModels.kt:22`, `core/network/impl/src/main/kotlin/dev/proflyder/home/core/network/AccessClient.kt:97`
- Problem: `AppModule.fromWire` drops unknown module names, and saving the editor always sends the complete known set. After the server gains a module, renaming a token from a phone that is not updated yet silently revokes that module from the token.
- Fix: send `modules = null` when the switches did not change, and keep unknown names in the model for other edits. S.

## AND4-18. Access and Secrets keep hand-made singleton stores that never reload

- P3, design, size M
- Where: `features/access/impl/K/access/data/RemoteAccessRepository.kt:23`, `features/secrets/impl/K/secrets/data/RemoteSecretsRepository.kt:31`
- Problem: Decisions 64 and 65 put feature data in an `EntityStore` in the feature scope, reloaded on `SyncSignal.Stale`. Both repositories are `AppScope` singletons with their own `MutableStateFlow`. The token list loads once per process, so changes made elsewhere, or a different bearer token entered in Connection, leave the old list until a manual pull. A refresh started before a mutation can also overwrite the mutation's result.
- Fix: move both lists to the shared store and feature scope, and subscribe them to `Stale`. M.

## AND4-19. Notification history keeps the time zone of the process start

- P3, bug, size S
- Where: `features/settings/impl/K/settings/presentation/NotificationHistoryViewModel.kt:127`
- Problem: `historyZone` is a top-level value read once per process. After travel or a manual zone change, entries are grouped under the wrong day until the process restarts. "Today" is also recomputed only when the list or access changes, so a screen left open over midnight keeps the old headings.
- Fix: read the zone inside `derive`, and rederive when the screen becomes visible. S.

## AND4-20. Unused states and fields

- P3, dead-code, size S
- Where: `features/connection/impl/K/connection/presentation/ConnectionViewModel.kt:21`, `features/connection/impl/K/connection/presentation/ConnectionViewModel.kt:102`, `features/connection/impl/K/connection/presentation/ConnectionViewModel.kt:40`, `features/secrets/impl/K/secrets/presentation/SecretsCatalogViewModel.kt:34`, `features/vpn/impl/K/vpn/transport/openconnect/OpenConnectSettings.kt:15`
- Problem: `persist` is always called with `testAfter = true`, so its other branch, `ConnectionNotice.SAVED` and the `connection_saved` strings are unreachable. `hasStoredToken` and `unlocking` are written but never read. `OpenConnectSettings.authentication` is parsed but never used. Lint misses the string because the unreachable branch still references it.
- Fix: delete them. S.

## AND4-21. The riskiest code in the group has no behavioural tests

- P3, tests, size M
- Where: `features/connection/impl/BUILD.bazel`, `features/vpn/impl/src/test/kotlin/dev/proflyder/home/feature/vpn/AllVpnImplTests.kt`, `features/vpn/impl/src/test/kotlin/dev/proflyder/home/feature/vpn/Fakes.kt:153`
- Problem: `connection/impl` has no test target at all, although it saves and removes the bearer token. In VPN, `RemoteVpnProfiles`, `VpnKeyVault`, `VpnCertificateStore`, `VpnViewModel` and `VpnStatusService` have no tests, and the fakes return at once, so they hide the ordering problems in AND4-03 and AND4-04.
- Fix: add ViewModel and repository tests with a fake API and an in-memory DataStore, and fakes that can suspend. M.

## AND4-22. The Android README contradicts the code in four places

- P3, docs, size S
- Where: `README.md:36`, `README.md:49`, `README.md:235`, `README.md:584`
- Problem:
  - Line 36 lists Notification history as a Settings entry; line 1040 and the layout say it opens only from the bell. Scenarios and System are missing from that list.
  - Line 49 calls the owner token immutable; the app and server allow renaming it, and the editor says so.
  - Lines 235-258 say Lint, detekt, the tests and the APK share one CI job and one Bazel call; `platform/ci/units.mjs:599` and decision 66 have three units and three jobs.
  - Line 584 says backup and device transfer are disabled; the manifest sets `allowBackup="true"`, and lines 454-463 describe the backup in detail.
- Problem: 
- Fix: correct the four passages, and link to decision 66 instead of repeating the CI layout. S.
- Also reported as: AND2-20, AND3-21
