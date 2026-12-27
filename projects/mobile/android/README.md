# Home Android client

Kotlin/Android management client for the home server. The server owns
scheduling and execution; the phone manages server state, reads the Home
catalog and is an optional delivery channel (push, find phone). One Activity,
Fragment screens, Metro compile-time DI, feature API/implementation modules,
a typed router. Device acceptance and open work: [STATE](../../../docs/STATE.md),
[PENDING](../../../docs/PENDING.md).

## Features

- Bottom tabs: **Home** (catalog, live rows, quick-actions dial),
  **Music** (the station player), **Time** (pager over
  Alarms / Timers / Reminders), **Chat** (assistant sessions: list with
  pin, archive, rename, delete and a fixed new-chat FAB; the server's system
  sessions, the speaker session and the alerts session under it, are always
  pinned first, above the archive row, have no long-press menu and no
  conversation actions; search opens from the toolbar magnifier and
  turns the title into a field, back or the cross closes it and clears the
  filter; a conversation opens full screen with
  `ScreenChrome.IMMERSIVE` and its own floating glass header and input bar). **Scenarios** (builder for
  `home.v1.ScenarioService`) and **System** (home dashboard from `mcp-gateway`)
  are Settings entries; their routes and deep links are unchanged.
- Assistant instances: the server directory `GET /v1/instances` (id and
  title per instance, e.g. "Personal | Work") drives a
  switcher (pill tabs over a swipeable pager on the chat list, one page and
  list per instance; the same pill tabs on the assistant panel overview),
  shown only with more than one instance. The choice lives in
  `SelectedAssistant`, survives restarts (`AssistantSelectionStore`, DataStore)
  and an OkHttp interceptor sends it as `X-Assistant-Instance` on
  `/v1/assistant/*` and on requests that name no instance. A caller that belongs
  to one instance whatever is selected takes its `ChatClient` from
  `ChatClients.forInstance(id)`; an explicit instance on a request always wins
  over the selection. The sessions repository caches one snapshot per instance;
  a page loads when its instance becomes selected. An open conversation keeps
  the instance it was opened from: its route, event stream and outbox are keyed
  by instance and session, so switching the pills never redirects a message.
- Chat list pull-to-refresh: the spinner follows an explicit `refreshing`
  state that clears when the refresh job completes for any reason (success,
  failure, exception, cancellation); a failed pull shows a snackbar.
- Top app bar: **Call** (audio call to the station) and **Settings** (overlay
  over the current tab): Connection, Phone notifications and find, VPN home,
  Scenarios, Appearance, System; debug builds also show **Design system**.
  Notification history opens only from the bell.
- Access follows the token: the app reads `GET /v1/me` on start, when the
  bearer token changes, on the Access screen's pull-to-refresh, after a
  `SyncSignal.Stale` foreground return (the 5-minute staleness window) and at
  most once per 3 seconds after a `403 module_forbidden`, and when the server
  address changes. While nothing is known yet, a transient failure is retried
  with a growing delay (up to 30 s) in the foreground. It hides tabs,
  settings rows, quick tiles, toolbar actions and the action menu whose module
  the token lacks. Besides the HTTP body `{"error":"module_forbidden"}` that
  refresh also accepts the Connect `home.v1.ModuleForbidden` detail, and the
  screen renders the localized no-access state, not a generic server error.
- **System → Access** (only with the `admin` module) lists named application
  tokens with their modules, creates a named token with module switches
  (the plaintext value is shown once with Copy), renames tokens, toggles
  modules and revokes them with confirmation. The owner token can only be
  renamed. Modules this app version does not know stay on a token when it is
  edited. The screen sets `FLAG_SECURE` because it shows new tokens;
  `400`, `409` and `429` have dedicated localized messages.
- **System → Secrets** (owner with the `secrets` module) opens the
  `secrets-gateway` catalog: paths grouped by the first segment with their
  descriptions and a local search. The path screen shows versions and key
  names with masked values. A device biometric or credential unlocks the
  module once per process; `SecretsScreenFragment` asks for it on whichever
  secrets screen opens first, keeps the content hidden until then, and the view
  models request nothing before it. A non-exportable P-256 key in Android Keystore
  (TEE) signs every step-up challenge behind a per-use
  biometric or device credential; a reveal session lasts 5 minutes, while
  update, rollback and soft delete sign that exact operation. The key is bound
  once with a one-time code from the server through the **Bind** card above the
  catalog of an unbound phone; once bound, device management moves to the
  screen's toolbar overflow as **Device**; opening
  that screen never rotates an enrolled key, and **Re-bind** asks for
  confirmation. A staged key survives screen recreation and is promoted only
  after the server accepts it; leftovers are swept on the next open. Step-up needs Android 9 (API 28):
  `deviceSigner()` returns `UnsupportedDeviceSigner` on API 26–27 and the
  `@RequiresApi(P)` `AndroidDeviceSigner` above it, which composes
  `DeviceKeyStore` (aliases, key generation, signing key) and
  `BiometricSigning` (prompt and callback); the keystore calls and the prompt
  live in `core/devicekey`, shared with **Machines**. Before Android 11 the step-up
  prompt accepts biometrics only and has a Cancel button; the unlock prompt on
  Android 9 offers the screen lock through its second button
  (`BiometricPrompts`). `setInvalidatedByBiometricEnrollment`
  does not invalidate keys that allow the device credential, so enrolling a new
  biometric may leave the key usable; `setUnlockedDeviceRequired(true)` is set
  and re-bind/revoke are explicit. A tapped value re-masks after 30 s; copying
  goes through the shared `core/ui` `SensitiveClipboard` (also used for a newly
  created access token), which marks the clip sensitive and clears it after
  30 s, or when the app next comes to the foreground if the phone slept through
  that moment. `SensitiveClipboard.forProcess` runs the clear on the process
  lifecycle scope, so leaving or recreating the screen does not cancel it.
  Android hides the clipboard from an app without focus, so when the clip
  cannot be read it is cleared anyway: something the user copied elsewhere in
  those 30 s may go with it. A clip that is readable and different is kept. Every secrets screen
  sets `FLAG_SECURE` through the `core/ui` `SecureScreen`, and a dialog that
  shows or takes a secret calls `hideFromCapture()`, because a dialog has its own
  window. Secrets notifications use `VISIBILITY_SECRET` so paths
  stay off the lock screen, the client is excluded from network inspection and
  values are never cached on disk.
- **System → Machines** (`features/nodes`, the owner or a phone that is already
  enrolled) opens time-limited access to agent programs on own computers over
  [agent-hub](../../../solutions/agent-hub/README.md); see
  [Machines](#machines).
- **System → Assistant** (owner with the `chat` module) is the read-only
  `features/assistant` screen over mcp-gateway `/v1/assistant/*`: **Agents** (bb
  threads of the personal profile with status and runtime), **Reports**
  (`/report` answers from Telegram, a row opens the full text) and **Voice**
  (voice proxy and assistant health, agent mode, recent speaker requests with the
  reply and latency, plus a **Sign-in** block with the CLI and each MCP
  server state; a required sign-in hints at `/login` in the bot or
  `mise run assistant:cli`), **Toolsets** (the assistant's toolsets: enabled,
  keys configured, tool count; a row opens the tool list) and **Skills**
  (installed skills by category). Memory and enabling or disabling are not
  shown: the assistant API does not expose them. `HttpAssistantPanelRepository` keeps one `StateFlow` with a
  `Loaded` slot per panel; a failed refresh keeps the last value and shows a
  snackbar. The panel has no stop or cancel action for agents.
- Push over FCM: ordinary notifications with a `home://` deep link and the
  loud find-phone ring. Built-in VPN home (WireGuard, OpenConnect hand-off).
- No offline cache and no generic task UI. The phone only
  queues one-shot `EnqueueTask` runs; the server executors (`ha-control`,
  `ha-scenario`) run them.

- **Music**: the station `media_player` through ha-control `/v1/player*`
  (`features/music`). `HttpMusicPlayer` polls every 1 s in the foreground while
  a track plays or is paused, 5 s otherwise; in the background 5 s
  playing, 15 s paused, no polling when idle. Without access to the `home`
  module nothing is polled and the player state is cleared. Commands apply optimistically and re-read after 400 ms. The
  position is extrapolated locally from `positionMs` normalised to server time.
  A slow poll is finished, not cancelled by the next tick, and a response
  requested before the latest command is dropped. Artwork that fails to load is
  retried with a backoff of 1 s to 5 min while the track stays; `DecodedCovers`
  decodes it once off the main thread and every consumer shares that bitmap.
  A paused track stays active: Music Assistant reports a paused Sendspin
  stream as `idle`/`on` with the title still loaded, and both ha-bridge and
  `PlayerClient` map that to `PAUSED`, so pause keeps the player, artwork and
  controls instead of falling to idle. A mini player sits above the bottom
  navigation on every tab (`BottomSlotContribution`, including **Music** while
  the full player is collapsed). `StationMediaControls` keeps a framework
  `MediaSession` with a remote `VolumeProvider` (hardware volume keys set the
  station volume while the session is active) and a `MediaStyle` notification
  when notifications are allowed. No foreground service: the session only
  mirrors server state; the notification times out after 10 minutes only while
  playing (a paused notification has no timeout). A poll that changes nothing
  but the position republishes the session and notification only when the
  position is more than 1 s off the extrapolated one, or after 5 minutes, which
  keeps the notification of a long track from timing out.
- **Music UI**: the **Music** tab is the Bulb Tide hero
  ([`solutions/bulb/android`](../../../solutions/bulb/android)) or the
  loading/not-configured/unavailable/idle/offline message. The shared mini
  player (artwork, title, play/pause, next) sits above the bottom navigation
  on every tab. Tap or swipe up on the mini player to open the full-screen
  player overlay (artwork, title,
  seek, previous/play-pause/next, volume) without switching tabs. Back, the
  collapse button or a drag down closes it; the overlay collapses when the
  station has no active track (stop/off, not pause). The overlay and the tab
  share one `MusicViewModel` and one `PlayerSheetState` (`MusicUiState.sheet`
  is the single source of truth; sheet callbacks only dispatch intents), so
  state survives opening and closing the overlay and switching tabs. A 404 or
  `not_found` from the player endpoint is the "not configured" state.
- **Bulb input**: the phone never receives PCM or the station audio stream.
  The scene is an external-features session (`Motion.external()`, Bulb C ABI
  `bulb_create(0,0)`). While the track is playing and the hero is visible,
  `StationMotionFeed` streams analyzed features from the station at 100 Hz
  (10-value frames every 10 ms) through ha-control `GET /v1/player/motion`
  (`MotionClient`, `application/x-bulb-motion`): ha-bridge relays Pulsar's
  `GET /v1/motion` on port 8929. Empty `motion_allow` admits only loopback;
  the home deployment sets it to the K3s node. The protocol and access rules
  are in
  [Pulsar architecture](../../station/pulsar/docs/architecture.md#pulsar-motion)
  and [Pulsar README](../../station/pulsar/README.md); the relay is in
  [ha-bridge](../../../solutions/ha-bridge/README.md). `MotionFrames` is only
  a frame buffer (prefill 8, at most 40; an epoch change or STOP clears it,
  IDLE keeps it); `MotionClient` drops the stream after 4 s of silence and
  `StationMotionFeed` reconnects, and the frame buffer resets when streaming
  stops (pause or hidden hero). Live
  features drive the scene through `Motion.controls`; a tick without a frame
  calls `Motion.gap()`. Everything after that lives in the Bulb core, the same
  code the Wallpaper Engine wallpaper runs
  ([Bulb design](../../../solutions/bulb/DESIGN.md#one-behaviour-on-every-surface)): AGC, adaptive beats
  and accents, the size pulse, a 0.5 s hold without events, a 1.4 s fade into
  the per-track ambient motion, the palette and its hue rotation. The app only
  sends the track (`title|artist|album`, playing, volume) and the artwork
  sampled to 48×48 ARGB (`SampledArtworkLooks`); the core picks the cover
  palette or one of eight fallback palettes by track and cross-fades in
  1.5 s. `androidx.palette` is no longer used.
- **Background reflections**: `BulbRenderer` draws `BulbLayer.spill` (shader
  `spill.wgsl`) before the bulb in the same `GLSurfaceView`; switch
  `R.bool.music_bulb_reflections`, default `true`.
- **Bulb rendering**: one `GLSurfaceView` (GLES 3) per view; `Motion` and
  `BulbLayer` live on its GL thread (Bulb sessions are thread-local; a new GL
  thread gets a fresh native `Motion`). The hero is active only while the tab
  is started and the station has an active track with the overlay collapsed.
  While playing it renders continuously; a paused track uses render-on-demand
  (`requestRender` on scene changes). Leaving the tab, expanding the overlay
  or stopping closes the timeline/Motion and `BulbLayer` on the GL thread
  before pausing the surface; recreating them happens on the GL thread again.
  Without GLES 3 or when the JNI library cannot load (Robolectric, old
  devices) the static poster keeps the theme tint. See the [Bulb README](../../../solutions/bulb/README.md#android-and-the-station-feature-stream).

## App chrome

`MainActivity` owns the global chrome. The fragment container is full-bleed
(under the status bar, the toolbar and the bottom navigation); the toolbar
(`top_chrome`) and the bottom navigation (`bottom_chrome`) are
`GlassChromeLayout` overlays. Each records only the fragment container into a
`RenderNode` with a blur `RenderEffect` (API 31+, hardware rendering): the
window background first, so the sharp content under the bar is fully covered,
then the content; then a surface tint of about 66 %. Below API 31 a translucent
tint of about 91 %. Redraws follow scroll events of the content. Each block
draws one `colorOutlineVariant` 0.5 dp hairline and a fade on its content side
at the bottom of the combined glass rect.

The chrome publishes its size as WindowInsets (`MainInsets`): the container
receives `statusBars.top` = toolbar block height and `navigationBars.bottom` =
bottom block height (`underChrome`), re-dispatched when a chrome block changes
size. Screens consume insets one way: `BaseFragment` calls
`applyContentInsets(contentInsets())` on the primary vertical scroller (or the
screen root when fixed views sit above the scroller or there is none):
top/bottom padding, `clipToPadding=false`, consumed for the subtree, a list at
the top stays at the top when the inset changes. Screens only override
`contentInsets()` (FAB clearance, or `bottom = false` where a panel follows
the keyboard).

Screen header content that should scroll away (Home alarms slot, history
counters, secrets search) is the first list item: `ListHeaderSpacer` is the
leading adapter of a `ConcatAdapter`, its item is a spacer of the header's
height, and the header view (which may host a child fragment) follows the
spacer's position, so it scrolls under the glass like any row. Only
persistent controls (Time tabs) stay fixed: `GlassScreenHeader` inside a
`GlassHeaderLayout`, which dispatches `top = header height` to the rest of the
screen.

The pinned section header stays a normal, visible list item. While pinned
(`StickyGlass`) its background is a glass drawable with the bar's style (same
blur radius, backdrop fill and tint) that blurs the rows behind it, so bar and
header read as one surface; the header covers the bar edge (`GlassEdgeOwner`)
and draws the single hairline and fade itself. It does not sample the bar's
blur node: the header lives inside the content that node records, so the
reference would form a RenderNode cycle. Never draw one view into another
view's hardware canvas while it renders with alpha 0: its child RenderNodes
are culled with the invisible parent, so the copy loses its text (seen on
device in 0.1.0-82f92c8). Sections pin at the content top inset
(`StickyHeadersLayoutManager`).
Geometry is covered by `ChromeInsetsTest`, `ScreenInsetsScreenshotTest`,
`NotificationHistoryStickyTest` (real history adapter behind `ConcatAdapter`)
and `HomeScrolledGlassTest` (real Home renderer and adapter: the alarm slot
scrolls under the bar, the pinned room and the bar share one glass rect).

## Build and test

Prerequisites: macOS/Linux, JDK 21, Android SDK platform 36 and build-tools
36.0.0, NDK `28.2.13676358` (`ANDROID_HOME`, `ANDROID_NDK_HOME` or `ndk/`
under the SDK), tools from `mise.toml`. The APK targets `arm64-v8a` via
`//platform/android:arm64-v8a`. Root contract is `MODULE.bazel`: no
Gradle, no `WORKSPACE`.

```sh
mise install
bazelisk build --config=android //projects/mobile/android:app
bazelisk test  --config=android //projects/mobile/android:android_tests
bazelisk test  --config=android //platform/android/...
bazelisk test  --config=android //projects/mobile/android:android_lint
bazelisk test  --config=android //projects/mobile/android:detekt
adb install -r bazel-bin/projects/mobile/android/app/app.apk
```

- CI runs the APK, the tests and Lint as three units; the split and the reasons
  are in `docs/TESTING.md` and decision 66 in `docs/DECISIONS.md`.
- **Android Lint** is not part of `android_tests`. It uses
  the SDK `cmdline-tools;23.0` Lint CLI (`@android_lint_sdk`, a symlink of
  `ANDROID_HOME` whose jars are action inputs) with partial analysis: one
  cacheable `AndroidLintAnalyze` action per module (`--analyze-only` over that
  module's lint model: its sources, resources, manifest, compile classpath and
  the resources/jars of its module dependencies), then the test runs
  `--report-only` over all module models and fails on any error or warning
  (`-Werror`). Editing one module re-analyzes only that module.
  `lint.xml` is not a baseline; `tools:ignore`/`@Suppress` only for a
  documented false positive, scoped to the narrowest element. The two
  `Overdraw` path ignores in `lint.xml` exist because the Overdraw detector
  reads the application theme only from a manifest visited in the same Lint
  process; per-module analysis of a library cannot see the app manifest and
  falls back to `Theme.Holo`. The `UnusedResources` ignore covers only the
  generated `app/res/values/google_services.xml`: CI lints the app with the
  real `google-services.json` (same job as the release APK), and the Firebase
  SDK reads those strings by name at runtime, so Lint cannot see their use.
  The `CustomX509TrustManager` ignore covers only `core/hub` `PinnedKeys.kt`:
  the hub channel accepts exactly one enrolled node key instead of a
  certificate chain, and that JVM module has no `@SuppressLint`.
- **detekt**: `detekt.yml` plus the first-party
  `home-rules` plug-in in `platform/android/detekt-rules`. There is no
  baseline; every finding fails. It takes the module tests from the
  `android_tests` suite, so a test added there is checked too.

  | Rule | Enforces |
  | --- | --- |
  | `NoTry` | no `try`/`catch`/`finally`; use `runCatching`, `suspendRunCatching` (rethrows cancellation), `use {}` |
  | `NoElseIf` | no `else if` chains |
  | `LongLambda` | short lambdas |
  | `NoHardcodedUiText` | UI text only from resources |
  | `NoInlineJsonInTests` | test payloads in `src/test/resources/fixtures/*.json`, read via `core/testing` `TestFixtures` |
  | `PublicInImpl` | top-level declarations in `*/impl/src/main/` are `internal`/`private` (exceptions: [Metro and internal](#metro-and-internal)) |
  | `NoDirectStateWrite` | a `BaseViewModel` changes state only through `updateState` |
  | `NoUiOwnedControlState` | UI never flips `isChecked`/`isSelected`/`toggle()` itself |
  | `NoCodeLayoutManager` | layout managers are declared in XML, except a grid that installs a `SpanSizeLookup` |

- **Zero warnings.** Building the app and `android_tests` must not print
  `warning:` from first-party code, resources, manifests or rules (`warn =
  "error"`). The only silenced warnings are javac's for pinned third-party
  exec tools (`--host_javacopt=-Xlint:none -nowarn` in
  `platform/android/android.bazelrc`).
- `android_tests` include the real Metro graph (`AppGraphBindingsTest`
  resolves every ViewModel and startable), Robolectric smokes and screenshot
  tests (PNG in `TEST_UNDECLARED_OUTPUTS_DIR`) and an APK packaging gate:
  required runtime classes are defined in DEX and the deploy jar has no
  unresolved non-platform references. Tests do not replace device acceptance;
  no test places a live call.
- `platform/android/sign-release_test.sh` self-tests release signing with a
  throwaway key in the `android / android-app` unit.

## Android Studio

Plugin: **Bazel for Android Studio** (ASwB, `com.google.idea.bazel.aswb`,
[Marketplace](https://plugins.jetbrains.com/plugin/9185-bazel-for-android-studio)).
Its build must match the IDE build exactly (Settings → Plugins → Marketplace
picks it; AS 2026.2.2 = `262.10968.63`). Since 2025 ASwB is developed in AOSP
and ships only query sync; the JetBrains Bazel plugin does not support Android
targets, and Gradle sync is not used here.

1. Make the SDK visible to the IDE process (it runs Bazel itself; without
   `ANDROID_HOME` `bazel query` fails on `@androidsdk//:aapt2`):
   `launchctl setenv ANDROID_HOME ~/Library/Android/sdk` and
   `launchctl setenv ANDROID_NDK_HOME ~/Library/Android/sdk/ndk/28.2.13676358`,
   then restart Android Studio (or start it from a shell with both set).
2. Settings → Bazel Settings → Bazel binary: `bazelisk` from `mise`
   (`mise which bazelisk`).
3. File → Import Bazel Project → workspace = repository root → *Import project
   view file* → `projects/mobile/android/.bazelproject`.
4. Sync. Highlighting comes from source; to resolve generated code (R,
   view binding, Metro) and dependencies run *Bazel → Build dependencies* on
   a file or *Enable analysis* for the working set. The plugin writes its aspect
   into `.aswb/` (ignored by Git) and builds with `--config=android`.
5. Run/Debug: Bazel run configuration for `//projects/mobile/android/app:app`
   (`android_binary`, ABI `arm64-v8a`); unit tests via the gutter icon or a
   Bazel test configuration for a `kt_android_local_test`/`kt_jvm_test` target.
6. Side-by-side build: `//projects/mobile/android/app:app_preview` is the same
   app as `dev.proflyder.home.preview` labelled "Home Preview" (debug key), so
   it installs next to the release app for checking UI on a device.

Known limitations: no Gradle-style Build Variants, Compose preview or Layout
Inspector live updates; generated code appears only after *Build
dependencies*; the first dependency build is a full Android build (minutes);
an ASwB update after an IDE update is required, the plugin is pinned to one
IDE build.

## Signing

`rules_android` signs only with `--ks-pass pass:android` and no alias, so the
release key never enters Bazel. The APK from Bazel is an intermediate.

- **Release** (App Distribution): `platform/android/sign-release.sh <in> <out>`
  runs `zipalign -P 16 -f 4`, `apksigner` v2+v3 and **fails closed** unless the
  signer certificate SHA-256 equals `SIGNING_CERT_SHA256`. Inputs:
  `SIGNING_KEYSTORE`, `SIGNING_STORE_PASSWORD_FILE` (or `_PASSWORD`),
  `SIGNING_KEY_PASSWORD_FILE` (defaults to the store password),
  `SIGNING_KEY_ALIAS` (single alias when unset), `ANDROID_BUILD_TOOLS`.
  Passwords reach the tools only as `file:` references, never argv or logs.
  The key lives in OpenBao `ci/android-distribute` (fields:
  [SECRETS](../../../docs/SECRETS.md)); locally `mise run
  admin:android-distribute` passes it through fnox profile `android`.
- **Local debug**: when `platform/android/keys/home-debug.keystore` exists
  (gitignored symlink to a Bazel-only copy of the same key with password
  `android`), local APKs carry the personal certificate and `adb install -r`
  keeps app data. Without it Bazel falls back to the public debug key with a
  warning, and that APK cannot update an existing install.

  ```sh
  keytool -importkeystore \
    -srckeystore secrets/android/home-release.keystore \
    -srcstorepass:file secrets/android/home-release.store.password \
    -destkeystore secrets/android/home-debug.keystore \
    -deststoretype PKCS12 -deststorepass android -destkeypass android \
    -srcalias home-release -destalias androiddebugkey -noprompt
  ln -s "$PWD/secrets/android/home-debug.keystore" platform/android/keys/home-debug.keystore
  ```

- Check any APK with `apksigner verify --print-certs <apk>`; the personal
  certificate digest is `88ef5d61…04ad`. The certificate must never change:
  a new key forces an uninstall and loses the encrypted token.

## Distribution

`projects/mobile/android/distribute.sh` builds, verifies and uploads to
Firebase App Distribution (tester group `admins`, or `HOME_TESTERS_GROUP`).

- **CI**, on every PR that changes `projects/mobile/android/`,
  `packages/kotlin/` or `platform/android/`: `_android.yml` builds the APK once
  without secrets, with the release `versionCode`/`versionName`, runs
  `bazel test` with the same `--define`s and uploads `android-app-unsigned`
  (`app.apk` + `release-info.json`). `_android-release.yml` (Environment
  `Android`, OpenBao role `android-distribute`) waits for the whole `android`
  matrix, signs, runs `distribute.sh --upload-only` and uploads the signed APK
  as `android-app-apk`. Distribution is not
  part of `ci-ok`. A global invalidation (e.g. `MODULE.bazel`) runs the
  checks but publishes nothing. `google-services.json` comes from the
  repository variable `GOOGLE_SERVICES_JSON_B64` (not a secret).
- **Manual release**: `android-release.yml` (`workflow_dispatch` on
  `develop`, optional release notes) calls the same `_android.yml` and
  `_android-release.yml` with OpenBao role `android-release`.
- **Local**: `mise run admin:android-distribute -- --dry-run`, then without
  `--dry-run`. Firebase auth: an existing `firebase-tools` login (the pinned
  version is in `distribute.sh`) or `GOOGLE_APPLICATION_CREDENTIALS`.
- **Versions**: uploads use `versionCode` = UTC epoch seconds from
  `platform/ci/android_version_code.mjs` (see [Data across reinstalls](#data-across-reinstalls)) and `versionName` = `0.1.0-<shortsha>`; ordinary builds
  keep 1 / 0.1.0. Both are `--define home_version_code/home_version_name`,
  defaulted in `platform/android/android.bazelrc`.
- **Retention**: the daily `fad` job of `_cleanup.yml` deletes releases older
  than 24 h per app, always keeping the newest. Role `android-cleanup`; the
  service account needs `roles/firebaseappdistro.admin`. Dry run on a
  fixture: `node platform/ci/fad_cleanup.mjs --fixture
  platform/ci/testdata/fad-releases.json --now 2026-11-04T12:00:00Z`.

## Data across reinstalls

An update never needs an uninstall when two conditions hold: the new APK has
a higher `versionCode` and the same signing certificate. Both are now true for
every CI channel; the rest of this section covers what still comes back when
an uninstall does happen.

### Signing per channel

| Channel | Bazel APK | Installed APK | Key |
|---|---|---|---|
| PR (same repository) | `android-app-unsigned` (public rules_android debug key) | `android-app-apk` and Firebase App Distribution | release key, OpenBao `ci/android-distribute` |
| develop / manual `android-release.yml` | same | same | same release key |
| Local `bazel build :app` | `bazel-bin/.../app.apk` | `adb install` | `platform/android/keys/home-debug.keystore` if present, else the public debug key |
| Local `:app_preview` | `dev.proflyder.home.preview` | side by side | debug key, separate package |

`_android-release.yml` signs with `sign-release.sh`, which fails closed unless
the certificate SHA-256 matches `signing_cert_sha256`, so every channel carries
one certificate. The Bazel intermediate is published only as
`android-app-unsigned`; installing it over a distributed build fails with
`INSTALL_FAILED_UPDATE_INCOMPATIBLE`. Install `android-app-apk` (or the
Firebase build) instead. There is no separate `.preview` application ID in
CI: PR builds use `dev.proflyder.home`, like develop.

### versionCode

CI and `distribute.sh` take `versionCode` from
`platform/ci/android_version_code.mjs`: the build time in UTC seconds, checked
to be above the shipped floor (1 700 000 000) and below the Android maximum
(2 100 000 000, reached in 2036). PR, develop and manual releases share the
same clock, so a later build always has a higher code whatever its branch.
Ordinary local builds keep the cacheable default `1`.

Downgrades that remain:

- installing an APK built earlier than the installed one (an older PR
  artifact after a newer develop build): Android refuses it by design; take
  the newer build or uninstall;
- a local `bazel build :app` (versionCode 1) over a CI build: use
  `:app_preview`, or build with
  `--define home_version_code=$(node platform/ci/android_version_code.mjs)`;
- two runs that stamp in the same second get the same code; the second
  install is then an equal-version reinstall, which Android accepts.

### What the app stores

There is no Room/SQLite database, no EncryptedSharedPreferences and no
downloaded track library: music is the station's player, streamed state only.

| Data | Where | Protected by | Auto Backup / device transfer | Export file | After uninstall + reinstall |
|---|---|---|---|---|---|
| Server endpoints, timeouts | Firebase Remote Config cache | none | no | no | fetched again on start |
| Access token | DataStore `home_prefs` `bearer_token_ciphertext` | AES-GCM, Keystore `dev.proflyder.home.connection.token.v1` | ciphertext rides in the file, the key does not; swept on start | no | enter it again in Connection |
| WireGuard key pair, cached VPN profile | `vpn_wireguard_private_key`, `vpn_wireguard_public_key`, `vpn_profile` | Keystore `dev.proflyder.home.vpn.secrets.v1` | swept on start | no | new key pair and profile registered with the server automatically on the next connect |
| OpenConnect client certificate | `vpn_ocserv_p12`, `vpn_certificate_name` | same Keystore key | swept on start | no | import the `.p12` again |
| Secrets step-up key | Android Keystore P-256 (TEE), aliases in `home_secrets_device` SharedPreferences | non-exportable | never | no | Bind again with a one-time code |
| Machine keys and records | Android Keystore P-256 `nodes.channel.*`, `nodes.approval.*`; DataStore `nodes_records`, `nodes_next_host` | non-exportable; records hold no secret | records ride in the file and stay hidden without their key | no | enrol again; remove the old client on the machine |
| Internal intent token | `home_internal_intent` SharedPreferences | none | no | no | regenerated |
| VPN settings (route, auto-connect, on open, auth mode) | DataStore | none | yes | yes | restored |
| Appearance, assistant instance, favorites, control filter | DataStore | none | yes | yes | restored |
| Unsent chat messages (`chat_outbox/<instance>/<session>`; older `chat_outbox*` keys move to the default instance) | DataStore | none | yes | yes | restored and resent |
| Device id `push_device_id` | DataStore | none | yes | yes | same device on the server |
| FCM token and registration bookkeeping | DataStore `push_*` | none | in the file | no | FCM issues a new token, the app registers again |
| Update check time | DataStore | none | in the file | no | checks again |
| Chat media | `files/chat-media` for unsent files, `cache/chat-media` (64 MiB) for downloads | none | no | no | downloaded again on demand; unsent photos, files and voice are lost |
| Launcher icon alias | PackageManager component state | none | no | no | default icon until the theme is reapplied |

Auto Backup (`allowBackup`, `restoreAnyVersion`, `backup_rules.xml` for API
26–30, `data_extraction_rules.xml` for cloud backup and device transfer on 31+)
includes only `files/datastore/`. DataStore keeps all keys in one file, so
Keystore ciphertexts travel with it; Keystore keys never leave the device.
`UndecryptableDataSweeper` runs on every start: for each `SealedPreferences`
group (token, VPN) it removes a value that fails with a permanent cipher error
(`BadPaddingException`, `IllegalArgumentException`) together with its
companions, so the app starts as on a fresh install for that credential.
Transient Keystore errors keep the value. `restoreAnyVersion` lets a backup
made by a higher versionCode restore into a lower one.

**Settings → Export settings / Import settings** writes or reads
`home-settings.json` through the system file picker
(`PreferencesAppDataBackup`). The file has every DataStore key except sealed
values with their companions and device-bound push state; import merges it
over current settings and ignores sealed keys even if the file contains them.

### Checking on a phone

```bash
adb shell bmgr enabled
adb shell bmgr transport com.android.localtransport/.LocalTransport
adb shell bmgr backupnow dev.proflyder.home
adb uninstall dev.proflyder.home
adb install app-release.apk
adb shell bmgr restore dev.proflyder.home
```

Expect theme, VPN settings and favorites back, the Connection screen asking for
the token, and the VPN registering a new key on connect. Then export settings,
uninstall, install, import, and check the same.

## In-app updates

The phone updates itself from Firebase App Distribution; nothing is installed
without a tap.

- **Only the distributed build carries the updater.** `distribute.sh` and the
  release step of `_android.yml` pass `--define home_app_distribution=on`,
  which links the full `com.google.firebase:firebase-appdistribution`
  (`16.0.0-beta21`). Every other build compiles against
  `firebase-appdistribution-api` alone and hides the update UI; the generated
  `UpdateBuild.APP_DISTRIBUTION` flag is the only difference. The app manifest
  declares `REQUEST_INSTALL_PACKAGES` because `rules_android` drops library
  permissions; the full SDK adds its `InstallActivity`, `SignInResultActivity`,
  file provider and component registrars through manifest merging.
- **When it checks.** `UpdateCoordinator` (`features/update/impl`) is an
  `AppStartable` that reacts to `AppForeground` and waits for `AppActivation`
  first, so a background cold start runs no SDK call. The attempt timestamp is
  persisted in DataStore (`update_last_check_wall_millis`), so automatic checks
  happen at most once per 6 h across restarts. A manual check from Settings
  always runs.
- **Where it shows.** Settings → **System → Check for updates** shows the
  installed version and the last result. When a release is available,
  `UpdatePromptContribution` (an `AppActivityContribution` attached by
  `MainActivity`) opens our own dialog: version, release notes and
  "Update"/"Later". "Update" calls `updateApp()` on the tap and shows download
  progress; the system installer asks for confirmation. The app never installs
  by itself.
- **Tester sign-in.** App Distribution requires the tester's Google account.
  `checkForNewRelease` returns `AUTHENTICATION_FAILURE` until `signInTester()`
  succeeds; the dialog explains that the sign-in stays on the phone and offers
  "Sign in", then retries the check. The sign-in is stored by the SDK, not by
  the app.
- **Release notes** come from `distribute.sh` (`--release-notes`): the PR title
  for a PR release, otherwise the merge commit subject, plus the short SHA and
  the run URL. The dialog renders them as-is.
- **Failures** are mapped to our localized strings (offline, download, install,
  cancelled, unsupported, unknown); an automatic failure is logged and stays
  silent, a manual one opens the dialog with the reason. No failure path
  crashes.
- **Tests**: `features/update/impl:robolectric_test` drives `UpdateCoordinator`
  through a fake `AppUpdater` (throttle, activation gate, available/sign-in/
  failure/progress states) and renders the real dialog window in the Emerald
  theme, dark and light, with the `ru` locale; each screenshot asserts that the
  window paints the dialog surface and that the labels keep a 4.5:1 contrast
  against it. `app:apk_app_distribution_test` fails if the full SDK is absent
  with `home_app_distribution=on` or present without it.

First run on a phone: open the Settings row, tap **Sign in** once with the
Google account invited to the `admins` tester group, then tap **Update** when a
release is offered and allow "install unknown apps" in the system prompt. The
same SDK menu (shake or notification) is not needed; the row is the intended
entry point.

## Firebase and connection settings

Firebase provides Crashlytics, Remote Config and FCM; no Analytics. Crashlytics
sends stack traces, device model/OS and app version; collection follows the
`home_crash_reporting` bool. The bearer token, catalog contents and custom keys
are never sent to Google.

`google-services.json` is private (`secrets/android/`); Bazel reads it through
the gitignored symlink `platform/android/keys/google-services.json`, and
`platform/android/tools/google_services` turns it into
`res/values/google_services.xml` plus the Crashlytics mapping id. Without the
link the build succeeds with a warning and the app runs with Firebase
uninitialized.

Remote Config parameter `home_connection` (String, in-app default empty =
not configured) holds the endpoints; it never holds the token. Unknown keys
are ignored.

| Field | Required | Meaning |
| --- | --- | --- |
| `schedulerBaseUrl` | yes | scheduler base URL, no RPC path |
| `controlBaseUrl` | no | Home control (catalog, chat, system); empty disables those tabs |
| `intercomBaseUrl` | no | intercom signaling; empty disables calls |
| `secretsBaseUrl` | no | owner-only secrets-gateway; empty disables System → Secrets |
| `connectTimeoutMs` / `readTimeoutMs` | no | default 5000 / 20000, valid 1000–120000 |

```json
{
  "schedulerBaseUrl": "https://alarms.example.test",
  "controlBaseUrl": "http://192.0.2.28:8099",
  "intercomBaseUrl": "https://intercom.home.example.test",
  "secretsBaseUrl": "https://secrets.home.example.test",
  "connectTimeoutMs": 5000,
  "readTimeoutMs": 20000
}
```

Real values are set only in the Firebase console. Base URLs carry no paths:
the app appends the Connect RPC path or `/v1/...` itself. Invalid JSON, URL or
timeout is an explicit invalid state on the Connection screen, never a crash
or a request. The last loaded values stay usable when a fetch fails.

The one bearer token (scheduler, control, intercom, push and VPN
registration) is entered on the phone and stored only as ciphertext under a
non-exportable Keystore AES-256/GCM key in the app DataStore. If decryption
fails the token must be re-entered; there is no plaintext fallback. Backup
and device transfer carry only the ciphertext; the key stays on the phone (see
[Data across reinstalls](#data-across-reinstalls)). Tokens never go into URLs, `SavedState`,
arguments or logs, and diagnostics redact `Authorization`.

## Architecture

```text
projects/mobile/android/
  app/                    single Activity (chrome only), AppGraph, diagnostics
  core/
    model/                Android-free domain: Outcome/RemoteFailure, Clock, ServerClock, DeviceIdentity
    data/                 EntityStore, EntitySource, PagedList, FeatureScope (Android-free)
    runtime/              app scope, IoDispatcher, AppStartable, AppForeground, tickerFlow, Backoff
    config/ remoteconfig/ connection contract and its Firebase source
    settings/             DataStore + Keystore token
    network/{api,impl}    HomeHttp (Retrofit/OkHttp), Connect clients, /v1/me and access admin, RouteGate
    access/               AppAccessSession: token modules and module gating (Android-free)
    navigation/           typed routes, FeatureEntry, FragmentRouter, AppChromeState, DeepLinkResolver
    ui/ presentation/     base fragment/adapter, insets, StateViewModel, ScreenFragment, binders
    theme/ designsystem/  themes; every visual component (see core/designsystem/README.md)
    launchericon/{api,impl} launcher icon aliases
    testing/              TestFixtures
  features/<name>/{api,impl}
packages/kotlin/core/     shared Kotlin utilities
platform/android/         Bazel macros, Metro wiring, APK gate, signing, detekt rules
```

### Paged lists

Cursor lists are assembled from core pieces; a screen declares only its model,
its source and its own actions.

1. The model implements `Keyed` (`core/model`); no `keyOf` lambdas.
2. The data source implements `PagedSource<T>` (`core/data`) and returns
   `Page<T>(items, next)`; `PagedList` owns the only
   `StateFlow<PagedState<T>>`. `PagingReducer` is pure: `Refresh`, `Reload`
   (merge the first page into the loaded tail; a page without a cursor is the
   whole list and replaces it), `LoadMore`, `Retry`; transitions
   and `LoadState` are tested without coroutines.
3. The repository implements `PagedSource`, owns `PagedList`, and exposes domain
   commands. Mutations are `ListEdit.Update` / `Remove` / `UpdateAll` committed
   through `PagedList.commit`, which rolls back only the edited keys on failure.
   `hide(key)` filters an item from the current state and from every incoming
   page (pending delete); `reveal(key)` restores it; `drop(key)` removes a
   server-confirmed item without hiding its key. Sync signals dispatch
   `PagingAction.Reload` or `drop`, never a full reset.
4. The screen ViewModel extends `PagedStateViewModel<T, S, I, E>` where `S :
   PagedScreenState<T>` (`pages`, `pendingRemoval`). The base owns
   `UndoableRemoval` and a private `PagingHandler`, and exposes
   `dispatch(PagingIntent)`, `dispatch(ListItemIntent)` and the normal
   `dispatch(I)`; every action enters the ViewModel. The screen intent keeps
   only its own actions (Open/ToggleRead/ReadAll/Clear). The base starts
   collection itself in `init` and receives a `derive: (pages, pendingRemoval)
   -> S` lambda in its constructor; the screen derives rows/day sections and
   `hasUnread` there with its injected `Clock`, so the fragment only renders
   slices. The lambda must capture constructor parameters/locals, never fields
   initialised after `super`; then `Dispatchers.Main.immediate` is safe and no
   `startPaging()` call is needed. A failed removal commit (revealed item) maps
   to `E` via `pagingFailure`.
5. The fragment wires the list with one `PagingBinder` call (RecyclerView,
   `ListStateViews`, content adapter, failure text, `PagingIntent` sink,
   optional `SwipeRefreshLayout`) and renders with
   `render(S::pages, binder::render)`; the binder has no flow subscription and
   no second state channel. `UndoBinder` renders `pendingRemoval` through
   `UndoNotice` and sends `ListItemIntent.Undo`. `PagingBinder` lives in
   `core/presentation` next to the shared intents, because `core/ui` cannot
   import them without a dependency cycle; it only uses core-ui views and the
   footer adapter. It installs `ConcatAdapter(content, PagingFooterAdapter)`,
   `loadMoreNearEnd`, retry and loading/empty/error rendering. Swipes are
   declared with `SwipeAction(direction, SwipeStyle, onSwiped)`/
   `swipeAction(...)` and `SwipeActions(left, right, itemAt)`;
   `SwipeStyle.Delete`/`ToggleRead` keep icons and theme attrs in core/ui, and
   each action calls `viewModel.dispatch` itself. The callback resets the
   holder after every swipe and draws only the active action background, so no
   plaque remains.

The screen state keeps `PagedState<T>` as one field; day sections, counters and
badges are selectors in `render`.

### Module rules

- A feature is `api` (contracts, pure rules) + `impl` (data, domain,
  presentation). An impl depends only on its own api, core modules and
  `packages/kotlin`; no impl imports another impl. `app` is the composition
  root and the only module that links every impl.
- Features and `app` depend on `core/network/api`; `app` links
  `core/network/impl` so Metro sees its contributions. `HomeHttp` is the only
  Retrofit/OkHttp factory: redirects off (a bearer never follows a
  `Location`), only `@Idempotent` calls are retried (OkHttp's own connection retry is off,
  because it would repeat a command the server has already read), streams (chat SSE,
  intercom `Watch`) have no read timeout and no inspection interceptors.
  A dropped stream reconnects with `Backoff`, whose delay starts over once the
  stream delivers a value. After a reconnect the intercom watch reads the call
  again, because an event may have been lost, and it ends when the server refuses
  the token.
  A DNS or connection-establishment failure is retried for about 2 s
  (three attempts) before it becomes `RemoteFailure.Offline`, so a lookup that
  fails right after resume or a network switch does not flash "offline".
- `RouteGate.await()` holds every request until all `RouteCondition`s pass
  (network present, settings loaded, VPN tunnel not switching), at most 20 s.
  A retry of an `@Idempotent` call waits for the gate again, and reopening
  the gate after a tunnel switch evicts the OkHttp connection pool
  (`ConnectionHealth`), so a refresh right after VPN up/down succeeds.
- The VPN profile request (`@OutsideTunnel`) skips the VPN condition of the
  gate: connecting may need that profile first. While a connect command runs,
  other requests wait until it settles (connected, failed or skipped).
- VPN auto-connect yields to the user: a manual on/off (toolbar, tile, VPN
  screen, notification) is stored in `UserVpnIntent` (one `StateFlow`, bound
  to the physical networks it was made on). While it holds, the policy does
  nothing; a different network clears it and the policy decides again.
- Every tunnel start carries a `ConnectOrigin`. `USER` always runs;
  `AUTO_POLICY` runs only when the network is classified `Away` at start;
  `NETWORK_RESTART` (endpoint change after a network switch) needs a known
  network. Only `USER` failures away from home show the "no handshake"
  fallback and its notification; an `AUTO_POLICY` failure is logged and ends
  as `Disconnected`, a failure once the network turns out to be home is
  `NotNeededAtHome`, a failed restart quietly ends as `Disconnected`.
- Android restarts the WireGuard `VpnService` with an empty intent after the
  process is killed (sticky service) and for always-on VPN; both arrive as
  `SystemVpnStarts`. They never connect directly: `AutoConnectCoordinator`
  waits up to 15 s for the environment and asks the same `AutoConnectPolicy`
  (background: only "auto-connect away" and only `Away`, a manual off holds).
- A cold process start starts `AppStartable`s but not user data work: the
  auto-connect watcher and every network startable (`/v1/me`, Remote Config,
  push registration and token fetch, VPN profile sync) wait for
  `AppActivation`. It flips on the first foreground activity or a real sync
  signal (a push). Binding the VPN tile or starting a service alone therefore
  keeps the process silent; a `SystemVpnStarts` restart is still evaluated,
  so always-on VPN keeps working.
- `Unknown` never connects and is never guessed from a broken probe. `Home`
  needs the home host resolved to a private address that accepts TCP on a
  non-VPN network; `Away` needs that host resolved but not answering; no
  resolved address at all (DNS failure, a blocked network, no endpoint yet)
  stays `Unknown`. In the foreground the route shows "checking" for at most
  15 s, then the decision is logged as `ENVIRONMENT_TIMEOUT`. A network
  blocked for the app (Doze, data saver) is `Unknown`, not `Away`, so a failed
  home probe during sleep does not look like leaving home. When the same
  network was already classified `Home`, a blocked-status flap keeps `Home`
  instead of toggling `Home`/`Unknown`; a different handle still starts as
  `Unknown`.
- Decisions are logged: tag `VpnAutoConnect` (source, action, reason,
  environment, foreground, settings, manual wish; actions at WARN),
  `VpnController` (origin, `atHome`, skipped starts, exhausted outcome) and
  `VpnEnvironment` (classification changes).
  Nothing blocks an OkHttp or main thread; there is no `runBlocking` in core.
- Network inspection (logcat `HomeHttp`, Chucker) lives in `app/diagnostics`.
  It is opt-in: only `--define=home_network_inspection=on` on a debug install
  links it. Release and Firebase distribution builds carry no inspection
  interceptors, Chucker notifications are off even when linked, and the HTTP
  body logger is enabled only in a debuggable build.

### One-way data flow

- Every screen is a `ScreenFragment` (or `ScreenBottomSheet`) on a
  `StateViewModel<S, I, E>`: one `StateFlow<S>` changed only through
  `updateState`, typed intents in (`dispatch`), one-shot events out. Messages,
  dialogs and navigation are events; a ViewModel has no `Context`.
- Screen lifecycle has two hooks. `onScreenCreate` runs in `onCreate`, once
  per instance: the event collector, typed result listeners, activity
  result/permission launchers. `onViewReady` runs per view: adapter, click
  listeners, binders and render subscriptions on `viewLifecycleOwner`.
- Events sit in `ScreenEvents` (a queue in the ViewModel) until a screen takes
  them. The collector runs from `CREATED`; each event waits for its own
  lifecycle state: `RESUMED` by default (navigation, dialogs), `STARTED` for an
  event that implements `DeliveredWhenStarted` (notices). An event is removed
  only when delivered, so a destroyed view or a rotation loses nothing.
- Rendering goes by slices: `render(selector) { value -> }` maps the state,
  skips equal values (also across stop/start) and runs on `STARTED`.
  `render(state)` stays optional for tiny screens. Derived data (rows,
  selection summary, speed dial) is computed in `derive(previous, next)` of the
  ViewModel and stored in the state, recomputed only when its sources change.
- Loading is explicit: a feature repository loads its store once when its
  scope is created; showing a screen or switching tabs never makes a request,
  the screen reads the store. The server is asked again only on pull-to-refresh,
  on a `SyncSignal` (`core/data` `SyncSignals`) and after the app's own
  mutations (they update the store). `EntitySync` connects a store to the
  signals: `Changed(entity, upsert, id)` fetches that one entity (or reloads
  the list when the feature has no single fetch, e.g. timers),
  `Changed(entity, delete, id)` removes it locally, `Stale` reloads the list.
  Signals come from silent FCM pushes (`type=sync`, decoded by `PushInbox`,
  sent by the scheduler after every mutation and engine tick, never to the
  device named in `Home-Device-Id`) and from `AppSyncSignals`, which emits
  `Stale` when the app returns from background after `StalenessPolicy`
  (5 minutes). A signal reaches only live feature scopes; a scope created later
  loads fresh data anyway. The control catalog (device states owned by Home
  Assistant, no change feed) keeps its foreground polling. `ScreenVisibility`
  is fed by the screen's view lifecycle, never by `subscriptionCount`; tickers
  use `visibility.visible`.
- Pull-to-refresh names its scrolling views: `setupPullToRefresh(list,
  appBar) { }` installs `OnChildScrollUpCallback`, so a `SwipeRefreshLayout`
  whose direct child is a wrapper (`FrameLayout`, `CoordinatorLayout` that does
  not forward nested scroll) still refreshes only at the top of the list. A
  `RecyclerView` is at the top when its first laid-out child is adapter
  position 0 and starts at `paddingTop` (`isAtTop()`); `canScrollVertically`
  is not used for lists because a zero-height first row (the empty hub on the
  home screen) makes its offset estimate positive at the very top.
- Sticky section headers: `StickyHeadersLayoutManager` (a `GridLayoutManager`,
  span count 1 for plain lists). The current header (`SectionedAdapter.isStickyHeader`,
  defaults to `isSectionHeader`; adapters wrapped in a `ConcatAdapter` are
  resolved through `sections()`) is its own item view, detached around every
  base layout and scroll call, ignored by the recycler and laid out last at the
  pin edge (`StickyPinEdge`: `paddingTop`, or the content top inset), so it draws above the rows, takes taps and is pushed out by the next
  header. Adapter changes rebind it on the next layout; `scrollToPosition`
  keeps the target below it.
- Results between screens and sheets are typed: `object X : ResultKey<T>(T.serializer())`
  with a `@Serializable` value; the sender calls `setResult(X, value)`, the
  host registers `onResult(X) { value -> Intent }` in `onScreenCreate`
  (child fragment manager, owner = the screen), and the value reaches the
  ViewModel as an intent. Fragment results are kept while the host is stopped,
  on the back stack or being recreated. `OptionsSheet`/`WheelSheet` use
  `OptionsResult`/`WheelResult` keys. `AppEventBus` carries only signals
  between features that share no repository; "data changed" events are not
  used.
- Time and date pickers: a screen creates a `TimePickerHost` or
  `DatePickerHost` (`core/ui`) in `onScreenCreate` with its own tag. The host
  finds a picker the fragment manager restored after a recreation and listens
  to it again.
- Scenario form dialogs edit a form that is part of the editor state (draft,
  validation, process death), so they share the host editor's ViewModel through
  `hostScreenViewModels()` instead of returning a result.
- Several ViewModels per screen: `attach(viewModel, onEvent)` delivers events
  and visibility of a secondary ViewModel, `render(viewModel, selector)` draws
  its state. A section of another feature is a `SectionFragment` with its own
  ViewModel, placed into a slot with `section(R.id.slot, Key)`; the key and the
  contract live in that feature's api (`UpcomingAlarmsSection :
  ScreenSectionKey`), the fragment is contributed as `ScreenSection` from impl.
  The home screen shows the alarms section next to the control ViewModel.
  `refreshSections()` passes the host's pull-to-refresh to
  `SectionFragment.onHostRefresh`.
- Flow ViewModels: a fragment that is a `FlowMember` gets `by
  flowViewModel()` — one instance for every screen and sheet of the flow, kept
  while any of them is alive (also on the back stack) and cleared when the
  last one leaves. Actions shared by a list and its editor (delete with
  confirmation and undo, toggle) live in such an actions ViewModel
  (`AlarmsActionsViewModel`); an editor may use its flow's ViewModels, nothing
  reaches them through the Activity.
- ViewModel scopes: a screen's own (`screenViewModel()`), or `tabViewModels()`
  for list screens that must keep their state while the router replaces the tab
  (alarms, reminders, timers, scenarios, chat). The tab scope lives in
  `TabScopes`, keyed by the fragment's place in the tree, not by the Activity.
- Lists are declared in XML: `app:layoutManager`, `app:spanCount`,
  `app:stackFromEnd`, `tools:listitem`; detekt `NoCodeLayoutManager` rejects
  layout managers in code except a grid that installs a `SpanSizeLookup`
  (control).
- Controls never own state: `SwitchBinder`, `CheckableBinder`,
  `RadioGroupBinder`, `TextBinder` and `PillSegments` send an intent and keep
  the last rendered value until the state changes; programmatic rendering
  never reports back.
- No `onResume` refresh. A feature repository is the single source of truth:
  it implements `EntitySource` (`core/data`) over an `EntityStore` —
  `StateFlow<Map<K, V>>`/`items` plus `load: StateFlow<ListLoadState>`. Every
  mutation goes through the repository and updates the store from the server
  answer (`commit`); toggles and deletes are `optimistic` and roll back on
  failure; a background sync merges and keeps local writes made while it was in
  flight. A list that has no sync pushes of its own calls
  `refreshWhenStale`. A refresh requested during a running fetch (store or paged list) is
  remembered and runs once more when that fetch ends. Lists, editors and the home screen subscribe to the store; an editor
  closes itself when its entity disappears. `LatestLauncher` makes the last
  request win.
- Long server lists use the reusable paging stack; see [Paged lists](#paged-lists).
  Notification history is owned by the scheduler and fetched this way; the app
  has no local history copy. A one-shot startup cleanup removes the obsolete
  `push_notification_history` key left by earlier versions.
- Lists use `KeyedDiff`, which always returns a payload, so a partial change
  rebinds the same holder (`aspectPayload` per aspect) and never cross-fades.
- Editors share `EditorDraftSession`: draft, the create idempotency key bound
  to the endpoint, and a completion that survives process death, in
  `SavedStateHandle`. A request that may have reached the server is retried
  with the same key. When an alarm or reminder changed on the server meanwhile,
  the editor takes the new revision, keeps the user's fields and asks to save
  again.
- A polled screen separates `refreshing` (asked by the user) from `loading`:
  only the former drives the spinner and the failure notice.
- A device command that the server queued but nobody executed is reported:
  when the expected state expires, control reads the catalogue once more and
  says that the device did not respond if nothing changed.
- Navigation is typed: a destination owns its route and `RouteCodec`, the
  router passes Parcelable `RouteArgs`, a ViewModel emits `OpenRoute`.
  Deep links (push, notification history) go through `NotificationTargets`,
  `DeepLinkResolver` and `FeatureEntry.parse`; only the app's own `home://`
  scheme is accepted. A link to an owner-only screen that arrives before the
  access check finishes waits in `PendingLinks` (saved with the activity state)
  and opens once access is ready. A recreated activity does not open its launch
  intent again.
- `MainActivity` has no feature knowledge: it renders `AppChromeState` and
  attaches `Set<ToolbarContribution>`, `Set<ToolbarAction>`,
  `Set<DeepLinkSource>` and `Set<AppActivityContribution>` (an activity-bound
  presenter such as the in-app update prompt). Home quick-action tiles of
  other features come from `Set<QuickTileProvider>`.

### Shared infrastructure

- Logging goes through `AppLogger` (`core/model`): `DebugAppLogger` or
  `ReleaseAppLogger` (warn and above) by `AppEnvironment`, `FakeAppLogger` in
  tests. detekt forbids `android.util.Log` outside `LogcatAppLogger`.
- `AnalyticsTracker` is a `CompositeAnalyticsTracker` over
  `Set<AnalyticsBackend>`; each backend declares the environments it runs in
  (today only `LogAnalyticsBackend` for debug). Every resumed `TrackedScreen`
  (`ScreenFragment`, `ScreenBottomSheet`) is reported automatically.
- Bottom sheets with their own state extend `ScreenBottomSheet<VB, S, I, E>`
  (same model as `ScreenFragment`, `by screenViewModel()`). Plain choices use
  `OptionsSheet` and `WheelSheet` from `core/presentation`; results come back
  through typed `ResultKey`s.
- Sectioned lists: the adapter implements `SectionedAdapter`, the list uses
  `StickyHeadersLayoutManager` (XML `app:layoutManager` or code) and
  `addFullWidthRows()` (edge-to-edge rows, inset dividers, rows call
  `applyFullRowRipple()`); grouped card backdrops are banned.
- A notice with an action is a `RouteNotice(message, route)` shown by
  `showNotice`: a snackbar with "Open" that opens the typed `Route`.
- Back handlers are registered with `addBackCallback`; `backDispatcher`
  prefers the enclosing dialog over the activity.

### DI

Feature data lives in a feature scope, not in `AppScope`:

- each data feature has a Metro `@GraphExtension(XScope::class)` (`XScope` in
  its api) with its repository `@SingleIn(XScope::class)`, and an
  `XFeatureScope` (`FeatureScope<XGraph>` from `FeatureScopes`);
- an owner takes a lease: a ViewModel through `scope.viewModel { graph -> }`
  (released in `onCleared`), a service in `onCreate`/`onDestroy`, a toolbar
  contribution for the Activity lifetime (`LeaseRelease`). All owners get the
  same instance; the scope is cleared 5 s after the last release, or at once
  when the app goes to the background with no owners;
- another feature leases a repository through `FeatureScope<XRepository>`
  exported from the impl (home leases timers, reminders and scenarios).

Metro's compiler plugin runs on every Kotlin Android compilation
(`//platform/android:defs.bzl`). `AppGraph` exposes only `appearance`,
`startables` and `inject(MainActivity)`; everything else is a contribution.

- Work that starts with the process is an `AppStartable`
  (`@ContributesIntoSet(binding = binding<AppStartable>())`);
  `HomeApplication` only iterates them. Nobody creates its own
  `CoroutineScope(SupervisorJob() + …)`.
- ViewModels are `internal`; a public `XViewModelSource` with an `internal
  constructor` is contributed into the `ViewModelSource` map with
  `@ClassKey`. Screens use `by screenViewModel()` / `by injectedViewModels()`.
- Framework-created components (services, tile, other activities) use member
  injection through a feature `@ContributesTo` injector (`VpnInjector`,
  `PushInjector`, `CallInjector`); there are no `object` service locators.

#### Metro and internal

Metro silently skips `internal` contributions from another module: the code
compiles, but the binding never reaches `AppGraph`. Therefore:

- implementations are `internal` + `@Inject` and are bound in one public
  `XBindings` interface (`@ContributesTo`, members `@Binds internal` /
  `@IntoSet`), e.g. `VpnBindings`, `CallBindings`;
- a class that is itself the contribution (`*ViewModelSource`,
  `*FeatureEntry`, `*ToolbarContribution`, `AppStartable`s) is public with an
  `internal constructor`, and its public members expose only API types;
- the only other public declarations in impl are custom views referenced from
  layouts (generated bindings are public).

`PublicInImpl` encodes exactly these exceptions. Tests in other modules
navigate by route string, not by an impl destination.


## Machines

`core/hub` is the client of the hub channel without Android types, so a plain JVM
test runs it against a pinned TLS peer. `features/nodes` adds keys, grants, the
loopback connector and the screens.

- **Keys.** Every enrolment creates two hardware keys: the channel key signs TLS
  handshakes without a prompt, the approval key asks for `BIOMETRIC_STRONG` on
  every signature and has no PIN fallback. A newly added fingerprint invalidates
  the approval key; the page then offers a key replacement, which uses a new
  invite and keeps the channel key. The phone commits to its keys first and shows the
  code only after the machine has answered; the secret goes out after that. Both keys carry an attestation over the
  challenge from the invite. The TLS certificate is the attested leaf alone, so
  it is not self-signed: the guard must read the key and ignore the issuer.
- **No StrongBox.** Android sets either `noAuthRequired` or `userAuthType` for a
  key. A StrongBox of one phone attested both for a key that needs a fingerprint,
  so it proves nothing about the fingerprint and the server refuses it. Keys are
  created in the TEE. A key made earlier keeps working until it is replaced.
- **Saved machines.** A Keystore or DataStore error may pass, so it never costs an
  enrolment. A machine with an unreadable key is hidden and stays saved; only
  *Forget* or its new enrolment replaces the record. Unused keys are deleted only
  against a decoded list that names at least one machine: a corrupt settings file
  is replaced by an empty one and must not look like "no machines". Undecodable
  text is never overwritten, so enrolment then ends with "not saved" before it
  contacts the machine.
- **Android 12 is the minimum** (API 31): older versions have no public TLS
  exporter, and without it a grant cannot be bound to the connection.
- **A grant** is one channel: challenge, check, prompt, signature. The phone signs
  only a statement whose node, client, target, app, action, duration and exporter
  equal its own order, and whose role is the one saved at the enrolment (for another
  client, the one in the client list). The prompt has different titles for own access
  and assistant tasks and shows the exact duration without rounding.
- **Connector.** While the process lives, the app listens on
  `127.0.0.<machine>:<port>` for every saved machine. Without an own open grant it
  resets each connection. Android may end the process at any time, and until the next
  start another app can take the address. The owner check protects the machine from
  such an app, but nothing protects the stock app from it. The host differs per machine because cookies ignore
  ports: with one host two machines would share a session of the stock app. Host
  and port are stored and never change; a taken address is an error, not a reason
  to pick another one, since the stock app keeps the address it was given. The
  host of a forgotten machine is never given to another one: `nodes_next_host`
  only grows, and after `127.0.0.254` no new machine can be added. A new enrolment
  of a saved machine keeps its host. A corrupt settings file loses the counter
  together with the machines; clear the data of the stock app after that.
- **Access never starts the VPN.** Auto-connect alone decides: up away from home, down
  at home, where the relay is reachable on Wi-Fi.
- **Owner check.** Right after accept the connector asks `getConnectionOwnerUid`.
  `EXPECTED_APP` is a UID with exactly one package, the known one, signed by the
  pinned certificate. `OTHER_APP` is reset before a byte is read and shown on the page.
  Android answers only for connections inside the own VPN; without an answer the owner is
  `UNKNOWN` and the connection is served.
- **At home any app on the phone can reach the T3 port while access is open.** The
  owner check has no answer there, so the sign-in of T3 itself is what stops such an
  app. Without an open grant every connection is reset, whoever made it.
- **Hold.** While access is open, a connection waits up to 8 s for a way to the machine
  instead of being reset. T3 Code doubles its pause after every failed attempt (1 to 2 s
  at first, 5 minutes at most; `retryDelayMs` in its `connection/supervisor.ts`), so fast
  refusals make the wait after an outage long. The hold is shorter than the 10 s limit
  of its HTTP requests. A pause that T3 has already begun cannot be cut from here: it ends
  early only when T3 comes to the foreground or the phone goes from offline to online.
- **Change of the path.** When the built-in VPN goes up or down, the grant and the
  listener stay, a waiting connection dials again, and a live stream is cut, because its
  addresses belong to the old path. T3 retries a lost session after about 0.25 s.
- **Dead sockets.** `AndroidSocketLiveness` ends a connection to the relay after 30 s
  without an answer. Keepalive alone is not enough: Linux sends no probes while sent data is
  unacknowledged and then retries for about 15 minutes.
- **Reason on the page.** The page names one of: no way to the relay (away with the VPN
  off, or no network), the machine is offline, access is closed. The relay answers for an
  offline machine with the TLS alert `unrecognized_name`, which becomes `NODE_OFFLINE`.
  The VPN is mentioned only in an environment classified `Away`.
- **App ids** follow the guard configuration of a node: `t3-owner` is the
  instance the stock app opens, `t3-assistant` takes only assistant grants and
  comes in `NodeStatus.assistant_apps`.
- **Access of an assistant** has no duration: it is opened once and stays until it is
  revoked. The app accepts `until_revoked` only for the role `assistant`; with any
  other role such a grant counts as closed. A machine that does not offer it gets a hint to
  update instead of the button.
- **Closing.** *Close access* cuts all connections at once and then tells the
  machine. If the machine does not confirm, the page says so and the request is
  repeated on the next connection while the process lives; the grant also ends by
  its own deadline. *Stop all* locks every machine and names those that did not
  confirm. Unlocking is possible only on the machine.
- **Service.** `NodeAccessService` runs only while access is open and carries
  the *Close access* action. Without an enrolled machine the feature makes no
  connection. Readings happen every 15 s only while a page is visible.
- **Enrolment** runs in `EnrolmentRun`, outside the page, and `EnrolmentService` keeps
  the process alive while the owner compares the code. Without it Android freezes
  the app in the background and the connection dies. The type is `specialUse`:
  `shortService` ends after 3 minutes, an invite lives 5, and `dataSync` is meant for
  transfers. The service stops with the outcome, with *Cancel* or 5 minutes after
  *Start*. Leaving the page does not cancel it. A connection lost after the code was
  shown needs a new invite; one that fails earlier leaves the invite unused.
- **Invites** come as an `agenthub1:` link from the system camera or as pasted
  text. The link is taken out of the intent at once and is never in saved state.
- **Signals.** FCM data `type=agent_signal`, `v=1`, `kind` (`finished`, `failed`,
  `needs_approval`, `needs_answer`, `resolved`), `node_id`, `ref` and
  `occurred_at_unix_ms`, named as in the signal of `hub-relay`. The text is
  local, the name comes from the phone, a signal of an unknown machine is dropped
  and `resolved` removes the notification with the same `ref`. Short turns and quick
  answers are filtered on the node, see the
  [adapter](../../../solutions/agent-hub/adapters/t3-adapter/README.md#signals).
- **Taps** go through `NotificationTapActivity`, which decides at the moment of the
  tap: the stock app if it is trusted, the relay is in reach and the access is open here,
  otherwise the machine page. It is an activity because Android 12 forbids a service
  or receiver to start one from a notification.
- **Question about access.** A connection to the address of a machine without open
  access is reset unread, and the app asks "Open access to <machine>?". This works
  only while the process lives. The reset comes before the owner check, so the
  text names no app, and any app on the phone can cause the question. Hence one
  question per machine and none for 10 minutes after a dismissal or a tap. It goes
  away when access opens. A tap opens the page and starts the fingerprint prompt for
  the default duration; the request is valid for one minute and one use, and is
  dropped if the machine is offline, locked or already open.
- Closing by the owner (*Close access*, *Stop all*) counts as a dismissal, otherwise the
  stock app reconnects and the question appears at once. An end by deadline does not.
- After access opened from the question, the stock app starts once, if the machine page
  stays visible and the address and the way to the relay are ready within 10 seconds.
- When the app side of a stream ends, the TLS socket is aborted without
  `close_notify`; the guard sees a reset, which is expected.

## Constraints worth knowing

- **Push identity.** The server keys a phone by `deviceId` = SHA-256 of the
  app-salted `ANDROID_ID` (random UUID if absent); the raw id never leaves the
  phone. The DataStore key stays `push_device_id`; the VPN profile uses the
  same id. Registration (`POST /v1/push/devices` on the scheduler URL) is
  reactive on token, server, name and version, plus every 24 h. A failed
  registration is retried after 5 s, doubling up to 10 minutes, and at once when
  the app returns to the foreground; a cleared token stops the retries.
- **Notification identity.** Ordinary notifications are tagged with the
  server's `notificationId`, so a new one does not replace an unread one and a
  redelivered one updates itself.
  "Update registration" re-requests a missing FCM token (a failed fetch at
  start is not final) and reports a typed result: no FCM token, server or
  token not set, or the server failure text; never a generic error.
- **Call foreground service** claims `phoneCall|microphone` (microphone only
  when `RECORD_AUDIO` is granted, Android 11+): with only `phoneCall` the
  microphone is cut once the call screen stops, e.g. when the proximity
  sensor blanks it. The proximity lock is held only on the earpiece route.
  If Telecom refuses the self-managed connection, the call is placed
  directly instead of hanging in "Dialing".
- **Call screen closing.** The screen closes on `IDLE` only after the call
  it started has left `IDLE` at least once. The decision is made in a single
  collector of the controller state, reading the current flags directly; it
  must not come out of the `combine` that renders the screen: `combine` may
  deliver the cleared "awaiting start" flag before its own copy of `DIALING`
  and then judge a stale `IDLE`, which closed the screen ~40 ms after start.
- **Find phone.** A high-priority FCM data message is the case Android allows
  a killed app to start a foreground service from. The ring uses
  `USAGE_ALARM` at max alarm volume and restores it; the ringer mode is never
  changed. The channel `home_phone_find_v2` is silent (the player is the only
  sound); the old `home_phone_find` is deleted on start because channel
  settings are immutable. Never `NotificationCompat.setSilent`: its group
  alert behaviour makes SystemUI suppress the full-screen intent. Loud-path
  permissions: `POST_NOTIFICATIONS`, notification-policy access (DND bypass),
  full-screen intent (14+). When Android refuses the foreground service, the
  request is shown as a full-screen notification and the ring starts once
  `FindPhoneActivity` is visible. A request older than 5 minutes by FCM
  `sentTime` is ignored.
- **Manifest.** `rules_android` drops library permissions, so the app manifest
  declares push and call permissions; WebRTC's NetworkMonitor aborts without
  network-state access.
- **WireGuard statistics** are read via reflection from the backend's UAPI
  text (`GoBackendUapi`), not `GoBackend.getStatistics`: its
  `Statistics$PeerStats` record extends the D8 global synthetic
  `com.android.tools.r8.RecordTag`, which `rules_android` drops without dex
  optimisation. `apk_runtime_closure` lists `RecordTag` as optional; nothing
  may touch `Statistics`. `TransportProtocolsTest` breaks if the private
  members are renamed.
- **VPN key and profile.** A WireGuard key is saved together with its profile,
  in one DataStore write and only after the server has accepted it, so a failed
  reissue leaves the old pair working. A new key is generated only when none is
  stored or the stored one is permanently unreadable. The cached profile is
  registered again with the same key when the app is in the foreground and the
  server is in reach (home network or a connected VPN), at most once an hour;
  the running tunnel takes the changes on its next start. For 35 s after a new
  key is registered the handshake timeout grows by the remaining time, because
  `wg-peer-sync` copies peers to the VPN server every 30 s.
- **VPN stopped by Android.** Turning the VPN off in system settings or
  starting another VPN app ends the tunnel through `HomeTunnel.onStateChange`;
  the app shows "Disconnected" and auto-connect decides again.
- **VPN routing.** The home router does not hairpin UDP, so at home WireGuard
  uses `peer.lanEndpoint`. Home detection needs no location permission: the
  scheduler host must resolve to a private address on a non-VPN network and
  accept TCP. External transports (OpenConnect via Cisco Secure Client or
  OpenConnect app) start only from a button; their status is "reported by the
  system", any system VPN counts.
- **Calls.** The phone is always the caller; media starts only after the
  server accepted the call. `Watch` uses Connect envelope framing over
  HTTP/1.1 and is open only during a call. Audio follows call state
  (`CallAudioSession`), not the screen, so rotation does not mute. Incoming
  calls are declined. Each call owns a `CallSession`: its scope, media and
  mutex. Signalling and closing WebRTC go through that mutex, and the next call
  waits until the previous one has released its media. Hanging up during
  dialing still ends the call on the server once its id is known. The audio
  route and Bluetooth SCO are reset after every call.
- **Server text.** Server messages are `LocalizedText` keys resolved to
  `@string/server_<key with dots as underscores>`; the server never sends
  display text. UI is English and Russian.
- **Scenarios.** Unknown oneof variants from a newer server are kept as raw
  JSON and block saving, so an old client cannot corrupt them. Limits mirror
  the server (`ScenarioValidation`).
- **Assistant profile switch** is the HA switch labelled `voice_profile`
  (`on` = named profile, `off` = default); another label id is set with
  `CONTROL_PROFILE_LABEL` on `ha-control`. Wake marks are the
  `script.wake_false_alarm` / `script.wake_missed` ids from
  `projects/home-assistant/ha-voice/scripts.yaml`.
- **Insets.** Everything is edge-to-edge through one mechanism in
  `core/ui/WindowInsets.kt`; no layout hard-codes bar sizes. The bottom
  navigation hides while the keyboard is open; pinned panels use
  `pinAboveKeyboard`, scrolling content `applyContentInsets` (via `BaseFragment`);
  `setupPullToRefresh` keeps the spinner under the glass from the same top
  inset (`setProgressViewOffset`, re-applied on every inset change).
- **Themes** are `ThemeOverlay`s applied in `onActivityPreCreated` before
  inflation (Material You: dynamic colours over Emerald). Stored keys are
  `emerald`, `system`, `neon`; a retired key stays in `AppTheme.legacyKeys`
  (`current` reads as `emerald`), so a rename never drops the user's choice.
  Screens use only theme
  attributes; `AndroidThemeColorTests` rejects literal colours and segmented
  buttons. No effect exists in only one theme. Adding a theme: one `AppTheme`
  entry, its palette, `@color/theme_<key>_*` and the overlay. Components and
  tokens: [core/designsystem/README.md](core/designsystem/README.md).
- **Cleartext LAN HTTP** is a deliberate private-network trade-off in
  `network_security_config.xml`; HTTPS uses the platform trust store, no
  pinning or custom trust managers.

## App identity

`dev.proflyder.home`, minSdk 26, target/compile SDK 36, JVM target 17.

## Launcher icon per theme

Each `AppTheme` has an `activity-alias` `dev.proflyder.home.launcher.<Name>`
targeting `MainActivity`, with its own adaptive icon
(`app_ic_launcher_<theme>`), built by one rule for every theme from colour
roles in `launcher_icon_colors.xml`: `background` = the theme's surface
container high, `glow` = its primary container (a wide radial halo),
`symbol` = its primary (the house and a soft primary light at the halo's
centre), plus a shared monochrome layer. Roles reference the theme
palette, so icons follow light/dark mode; the system theme maps the same roles
to wallpaper colours on API 31+. Only the alias of
`AppTheme.DEFAULT` is enabled in the manifest. `LauncherIcons`
(`core/launchericon/api`) is implemented by `PackageManagerLauncherIcons`
(`core/launchericon/impl`), which enables the target alias first, then
disables the others with `DONT_KILL_APP`, skipping writes when the state
already matches. `LauncherIconSync` (an `AppStartable`) applies the stored
theme's alias only when the process goes to background (`AppForeground`
moving from visible to hidden): the running task may have been launched
through the alias being disabled, and disabling it while visible makes the
system finish the task. The theme itself applies in-app immediately. `MainActivity` stays exported without a launcher
filter, so explicit intents and `getLaunchIntentForPackage` (push, VPN
notifications) keep working. A new `AppTheme` entry fails compilation in
`LauncherAliases` until its alias and icon exist.

## Notification icon per theme

Every notification uses its monochrome small icon tinted with the current
theme's primary (`NotificationAccent`). `phone-push` sends notifications
data-only, so the app, not the FCM SDK, builds them even in the background;
the `default_notification_*` meta-data in the push manifest only covers
messages still carrying a `notification` block. HyperOS in its own
notification style draws the cached application icon instead of the small
icon; that is a system choice and the app does not work around it.

## Notification bell

`NotificationBellContribution` (settings feature) adds a bell to the toolbar
end slot on every tab; it opens the notification history (`settings/history`),
which is not listed in Settings. The history and its read state live in the
scheduler (decision 67); tapping an entry or "Mark all read" marks it read, and
the bell badge shows the unread count (capped at `99+`).

The history row and the system notification share `NotificationTargets`
(`core/navigation`): the stored `deepLink` is normalized (`home://` optional)
and resolved through `FeatureRegistry`. `chat/session/<session>/message/<id>` opens that
conversation with the message focused, `?instance=<id>` selects the assistant
instance (legacy `chat/message/<id>` maps to
`home-app`), `alarms`/`timers`/`reminders` and `time/<section>` select
the Time tab on that section, and `secrets`/`secrets/path/<path>` open System →
Secrets; the gateway writes the audited path into the deep link. The target is
resolved against `AppAccessState` at render and at tap time (secrets need the
owner and the `secrets` module, every other target its `FeatureEntry.module`),
so a row whose module the token lacks has no chevron and is not clickable.
`settings/impl`'s rows show the chevron only when a gated target exists.
Sync pushes carry no notification, and the Access screen (`notificationLink =
false`) has no target, so both never open from the history.

### Screen chrome per destination

`FeatureEntry.screenChrome(destination)` decides the activity chrome for the
current route: `FULL`, `WITHOUT_BOTTOM_BAR` (the old `hidesBottomBar`), or
`IMMERSIVE`, where the glass top and bottom chrome are hidden and the screen
receives raw system insets (`MainInsets.showChrome`). The chat conversation is
the immersive user: `FloatingGlassHeader` (a `GlassHeader` inside
`GlassHeaderLayout`, so the list gets the header height as its top inset) and
`GlassPillLayout` pills for the header buttons, title and composer;
`pinAboveKeyboard` keeps the composer on the IME.
