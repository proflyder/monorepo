# bulb-engine

Native wallpaper engine. The core provides platform services: a window under the desktop icons, lock screen image, screen saver, audio, now playing, weather, clock, HUD and self-update. Wallpapers draw the picture through the `Wallpaper` trait; built in are `bulb` (default) and `shader` (a user WGSL shader). Crate layout, the wallpaper API and the naming decision: [docs/WALLPAPERS.md](docs/WALLPAPERS.md).

Bulb draws without a browser: the `//solutions/bulb` core directly, wgpu and winit, HUD rasterised on the CPU (cosmic-text and tiny-skia). It replaces `wallpaper/` (Wasm, WebGL, DOM HUD) and Wallpaper Engine. On Windows the window sits under the desktop icons, on macOS at desktop level. Audio comes from the system while something plays, otherwise from the station.

## Run

```bash
cargo run --release -p bulb-engine -- run
cargo run --release -p bulb-engine -- run --silent --width 1920 --height 1080
cargo run --release -p bulb-engine -- snapshot --out shot.png --hud-json core/testdata/hud-alerts.json --offline --no-clock
cargo run --release -p bulb-engine -- run --wallpaper
cargo run --release -p bulb-engine -- lockscreen --once --out lock.png
```

Window keys: `Esc` quit, `F11` fullscreen, `P` pause. `snapshot` renders one frame without a window with live HUD data and prints `SNAP HH:MM:SS` under `SYNC`.

```bash
bazel build //solutions/bulb/engine:bulb-engine
bazel test //solutions/bulb/engine/...
bazel build -c opt --platforms=//platform/bazel/windows:x86_64_windows //solutions/bulb/engine:bulb-engine
bazel build -c opt //solutions/bulb/engine:Bulb.app
bazel build -c opt //solutions/bulb/engine:Bulb.saver
./check-platforms.sh
./build-windows.sh
```

`check-platforms.sh` runs rustfmt and clippy for the Bazel Windows platform and `cargo clippy --target aarch64-apple-darwin` with zig from Bazel as the C compiler (needed by `ring`), so macOS code is checked on Linux too. `build-windows.sh` writes `out/bulb-engine.exe` and `out/SHA256SUMS`.

## Install on Windows

CI publishes the native unit `bulb-engine-windows` as an OCI artifact `ghcr.io/<owner>/bulb-engine-windows:<version>` (and `sha-<commit12>`) with `bulb-engine.exe`, `SHA256SUMS` and a provenance attestation: `oras pull`, then check `SHA256SUMS`.

1. Close Wallpaper Engine or remove it from autostart, so two engines do not draw the desktop.
2. As your user: `bulb-engine.exe install`. It copies the exe to `%LOCALAPPDATA%\Programs\Bulb`, creates `%APPDATA%\bulb\engine.toml` from the Bulb settings in Wallpaper Engine's `config.json` (read only; an existing `engine.toml` is kept) and registers two Task Scheduler tasks: `Bulb\Wallpaper` (at logon and every minute, interactive, least privilege; a run is ignored while the engine is up, so this is what restarts it) and `Bulb\LockScreen` (at logon and every `lockscreen.minutes`). `--no-lockscreen` or `lockscreen.enabled = false` skips the second and removes one left by an earlier install. A config that does not parse stops `install` before it changes anything. Reinstalling over a running copy ends both tasks, waits up to 5 s for the processes, kills them, replaces the file (up to 10 rename attempts) and starts `Bulb\Wallpaper` again.
3. Once as administrator, for the lock screen: `bulb-engine.exe lockscreen-setup`. It creates `C:\ProgramData\Bulb`, gives Users write access there and `QueryValues,SetValue` on `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP`, and sets `LockScreenImagePath`, `LockScreenImageUrl` and `LockScreenImageStatus` = 1. This works on Pro without Enterprise. Without it the task uses the user API `LockScreen.SetImageFileAsync`, which fails when policy forbids changing the lock screen and has no effect while the CSP policy is set.
4. Errors go to the terminal and to `%LOCALAPPDATA%\Bulb\bulb-engine.log`. The exe is a GUI app, so `cmd` does not wait and `%ERRORLEVEL%` stays 0; use `start /wait bulb-engine.exe install` or `(Start-Process bulb-engine.exe install -Wait -PassThru).ExitCode`.
5. `bulb-engine.exe uninstall` removes both tasks, stops the engine, deletes the install folder and keeps the config. If something stays, it exits with an error that names it; run from the installed exe, it cannot delete its own folder and says so. `lockscreen-setup --remove` as administrator removes the HKLM policy.

## Install on macOS

1. `bazel build -c opt //solutions/bulb/engine:Bulb.app`, copy `bazel-bin/solutions/bulb/engine/Bulb.app` to `/Applications`. The bundle is `LSUIElement` (no Dock, no menu). Starting `Bulb.app` without arguments (Finder, Spotlight, relaunch after the permission prompt) opens no window: with the agent installed it runs `launchctl kickstart gui/<uid>/home.bulb.engine`, otherwise it logs the `install` command.
2. `/Applications/Bulb.app/Contents/MacOS/bulb-engine install` writes `~/Library/LaunchAgents/home.bulb.engine.plist` (start at login, restart on crash, stderr to `~/Library/Logs/bulb-engine.stderr.log`) and loads it with `launchctl bootstrap gui/<uid>`.
3. System audio needs one permission. On macOS 14.2+ it is "System Audio Recording Only" (`kTCCServiceAudioCapture`, text from `NSAudioCaptureUsageDescription`): Bulb captures audio with a Core Audio process tap and never asks for or uses the screen. macOS shows the prompt when the agent process (`run --wallpaper`) first starts the capture. Plain `run`, a launch without arguments and the screen saver never start it, so they cannot cause the prompt; plain `run` takes audio from the station. To change the answer: System Settings → Privacy & Security → Screen & System Audio Recording → System Audio Recording Only. `bulb-engine request-permissions` only prints that path, because there is no public API to ask for this permission or to read its state. A denied tap reports no error and gives zeros, the same as silence, so `source = "auto"` stays on the station and `source = "system"` has no sound. If the tap gives only exact zeros for 10 s while another process plays, the log and the status name the setting, once until sound comes back. An app that plays pure silence triggers the same line. An earlier Screen & System Audio Recording grant is no longer needed and can be removed. Without `NSLocalNetworkUsageDescription` in `Info.plist` connections to the server failed silently with "No route to host".

   Below 14.2 the engine uses ScreenCaptureKit and needs Screen & System Audio Recording. The agent asks once per installed binary: the executable's SHA-256 goes into `~/Library/Application Support/bulb/screen-capture-requested`, and while it matches there is no second prompt; `request-permissions` asks again. Every 10 s the engine probes `SCShareableContent` and starts capture once it returns content; a capture that fails or is stopped is started again on the same interval. `CGPreflightScreenCaptureAccess` only decides whether to show the prompt, because its answer is cached per process. Errors are logged with domain and code once per change.
4. `install` copies `Bulb.app/Contents/Resources/Bulb.saver` to `~/Library/Screen Savers` with `ditto`, keeping the signature.
5. `bulb-engine uninstall` unloads and removes the agent, removes the screen saver, restores the original desktop pictures and deletes `~/Library/Application Support/bulb/lockscreen/`.

### Signing on macOS

Without a certificate `Bulb.app` and `Bulb.saver` are ad-hoc signed with designated requirement `identifier "home.bulb.engine"`. TCC does not keep the system audio permission across reinstalls of such a build, so system audio stays off until access is granted again. A stable signature needs a local self-signed code signing certificate in the login keychain:

1. Keychain Access → Certificate Assistant → Create a Certificate: name `Bulb Local Code Signing`, identity type Self-Signed Root, certificate type Code Signing.
2. Certificate → Trust → Code Signing: Always Trust. `security find-identity -v -p codesigning` must list it without `CSSMERR_`.
3. Rebuild. If Bazel cached an ad-hoc bundle, add `--action_env=BULB_SIGN_IDENTITY="Bulb Local Code Signing"`, which changes the cache key.
4. Copy the bundle, run `install` and grant access one last time; allow `codesign` to use the key permanently.

`macos/sign.sh` looks for `$BULB_SIGN_IDENTITY` and signs with `--identifier home.bulb.engine` (`home.bulb.saver` for the saver); the designated requirement then pins the certificate leaf hash, which stays the same across builds. Without the identity it stays ad-hoc. `install` re-signs an ad-hoc bundle in place when the identity exists, otherwise logs a warning. Replacing the certificate means granting access once more.

### Lock screen on macOS

On macOS 14+ the lock screen shows the main display's desktop picture. The wallpaper window covers the desktop, so the picture itself is free. With `lockscreen.enabled = true` the wallpaper process renders a frame when the session locks or the Mac or its screens go to sleep, like `snapshot --no-clock` (weather stays, macOS draws the clock) for each screen at its current pixel mode and sets it with `NSWorkspace setDesktopImageURL:forScreen:options:`. At most once per 3 hours, counted from the newest saved picture so that restarts do not add frames, and never with less than 20 GB free. `lockscreen.minutes` is used on Windows only.

Files are `~/Library/Application Support/bulb/lockscreen/screen-<display id>-<unix>.png`, a new name every time because macOS caches by URL; two per screen are kept. The original picture of each screen is saved in `originals.json` before the first replacement and restored by `uninstall` on screens that still show ours. A screen whose picture the user changed is left alone. Scaling options of the original are not saved.

Every new picture costs disk space for good. `WallpaperImageExtension` keeps an uncompressed copy of each one (58 MB for 5120x2880, about 105 MB for three monitors) in the container of `com.apple.wallpaper.agent`, which other programs cannot read or clean. Measured on macOS 27.3: writing new content under an already used name adds a copy as well, and macOS does not remove old copies in time. The earlier refresh every 5 minutes wrote about 30 GB a day and filled the disk. This is why the picture changes rarely.

What is known about the lock screen cache (macOS 27.3, read only):

- In a user session WallpaperAgent draws the lock screen from `~/Library/Application Support/com.apple.wallpaper/Store/Index.plist`, where desktop and lock screen are `Linked`. No separate refresh step is needed.
- `/Library/Caches/Desktop Pictures/<user UUID>/` is the login window cache before the session loads (after reboot, FileVault). Bulb does not touch it, so the login window may show an old picture after a reboot.
- A selected screen saver, or a wallpaper set to "Show as screen saver", may replace the desktop picture on the lock screen.

### Bulb.saver

A bundle with a `ScreenSaverView` subclass `BulbSaverView`; the executable is a `cdylib` (`//solutions/bulb/engine:bulb_saver`) with the same engine, rendering through wgpu/Metal straight into the saver view. It shows the drop, HUD, weather, clock and track; audio and track come from the station. System audio and Spotify/Music are not used: those permissions belong to the app, while `legacyScreenSaver` runs the saver. The config is read from the real home directory (`getpwuid`) because `HOME` in the `legacyScreenSaver` sandbox points into its container; the log goes to that container's `Library/Logs/bulb-engine.log`.

`legacyScreenSaver` on macOS 14+:

- It creates one view per screen, sometimes extra ones. All views share one `Engine` and GPU device; resources are created on `startAnimation` and freed on `stopAnimation`/`dealloc`.
- `stopAnimation` does not arrive after the saver exits and the process keeps calling `animateOneFrame`. Bulb listens to `com.apple.screensaver.willstop`: with no live preview views the process exits (`legacyScreenSaver` restarts it next time), otherwise only fullscreen views are freed.
- `animationTimeInterval` is `1 / render.fps`. There is no configure sheet; settings live in `engine.toml`.

## Self-update

On Windows, `run --wallpaper` checks `ghcr.io/proflyder/bulb-engine-windows` every `update.hours` (default 6, first check 2 minutes after start): takes the highest `X.Y.Z` tag, downloads `SHA256SUMS` and `bulb-engine.exe`, checks each blob against the manifest and the exe against `SHA256SUMS`, writes `bulb-engine.exe.new`, renames the current exe to `.old`, moves the new one in place and writes `bulb-engine.exe.release.json`. Once a minute the process compares its exe size and mtime with those at start and restarts when they differ: started by the task (`--supervised`), it exits with 75 and the task starts the new exe within a minute; started by hand or by a task from an older `install`, it relaunches itself with the same arguments. Run `install` once after updating from such a version to replace the tasks. It never installs a version below the one in `release.json`.

Probation: after a swap `bulb-engine.exe.probation.json` holds the new version, the previous `release.json` and a start counter, and `.old` stays. If the new exe runs 10 minutes, probation and `.old` are deleted. The counter covers one logon session (the logon id of the process token), so signing out or rebooting early does not count against the release. If it exceeds 3 (the exe crashes at start and gets restarted), the engine restores `.old` and the previous `release.json`, records the version in `bulb-engine.exe.rejected.json` and restarts; a rejected version is never installed again, the next one is.

Auto-update runs only when the running exe matches `release.json` by SHA-256. Without a record (manual or dev build) the loop is off and says so in the log; `bulb-engine update` runs it once by hand and creates the record.

### Provenance check

Before replacing the exe and before staging a DLL, each file goes through `release_provenance::verify_provenance` (`packages/rust/release-provenance`) with the identity from `update.rs`; `bulb-engine verify-release <file> --name <artifact>` does the same (exit 0 means accepted). Bundles come from `api.github.com/repos/proflyder/monorepo/attestations/sha256:<hash>`; a file is accepted when one bundle passes all of:

1. Sigstore verification with `sigstore-verify` (`=0.18.0`) against the public-good trusted root embedded in the crate: Fulcio chain, SCT, Rekor entry (inclusion proof and SET), certificate time, DSSE signature, subject digest equal to the file's SHA-256.
2. Certificate SAN `https://github.com/proflyder/monorepo/.github/workflows/_native-publish.yml@refs/heads/develop`, issuer `https://token.actions.githubusercontent.com`. GitHub puts `job_workflow_ref` in the SAN, i.e. the reusable workflow that signs, not the calling `deploy-home.yml`/`deploy-services.yml`.
3. Fulcio extensions: Build Config URI is `deploy-home.yml` or `deploy-services.yml` at `refs/heads/develop`, Source Repository URI is this repository, ref `refs/heads/develop`.
4. The statement is SLSA v1 with the artifact name and SHA-256 as subject.

`testdata/attestation-bulb-engine-0.1.63.json` in that crate is a real API response; its tests tamper with payload, signature, digest, name, SAN and Build Config URI. The crypto provider and key rotation: `packages/rust/README.md`.

`update.logon_provider = true` (only on the machine with the logon provider): the same loop reads `SHA256SUMS` of the newest `ghcr.io/proflyder/windows-logon-provider` release and, if its `HomeKompLogon.dll` is neither installed nor staged, downloads and checks the DLL and puts it in `C:\ProgramData\Home\KompLogon\staged` with `staged.json`. There is no hot swap because LogonUI holds the DLL; the `HomeKompLogonApplyStaged` task (SYSTEM, at boot) installs it. The macOS build is not published and does not update itself.

## Configuration

`bulb/engine.toml` in the OS config directory (`%APPDATA%`, `~/Library/Application Support`, `$XDG_CONFIG_HOME` or `~/.config`). `config-path` prints it, `--config` overrides it. Unknown keys are errors; every section is optional.

```toml
[server]
url = "https://control.home.example"
token_file = "/path/to/hud.token"

[weather]
enabled = true
place = "Testgrad"

[hud]
corner = "tr"
scale = 100
opacity = 85
palette = "orb"
adaptive = true

[clock]
corner = "auto"

[wallpaper]
name = "bulb"

[wallpaper.screens]
"DELL U2720Q" = "shader"

[scene]
black_background = false
reflections = true

[shader]
file = "/path/to/wallpaper.wgsl"

[render]
fps = 30
idle_fps = 10
idle_after_secs = 5

[audio]
source = "auto"
station = "192.0.2.10"

[media]
enabled = true

[lockscreen]
enabled = true
minutes = 5

[update]
enabled = true
hours = 6
logon_provider = false
```

- `wallpaper.screens` maps a monitor name (logged as `wallpaper on N screen(s) [...]`) to a wallpaper.
- `hud.palette`: `orb` (accent in the drop's hue), `lilac` (accent in the background hue) or `dual`. `hud.adaptive = false` keeps a static palette.
- `audio.source`: `auto` uses system audio until it is really silent (raw capture RMS over 1 s below −62 dBFS) and the station otherwise; `system`, `station`, `silent` pick one. `lockscreen.path` overrides the file (Windows only).
- `place` is `lat,lon` or a city. Empty: Windows.Devices.Geolocation or CoreLocation if access is already granted, else IP lookup (`ipwho.is`, then `ipapi.co`). Coordinates are rounded to 0.01°, cached for a day in `location.json` and never logged. The HUD poll looks the place up again once a day; a failed lookup is retried after 1 minute, doubling up to 1 hour, and the old coordinates stay in use meanwhile.
- `url` must be https; http is allowed for `localhost` and loopback addresses. HUD, now playing and motion share this check (`server.rs`). Prefer `token_file` over `token`.
- Log: `%LOCALAPPDATA%\Bulb\bulb-engine.log` or `~/Library/Logs/bulb-engine.log`, rotated to `.log.1` at 1 MB; `BULB_ENGINE_LOG=<file>` redirects it. `snapshot` and `run` without `--wallpaper` are dev commands and log only to stderr unless `BULB_ENGINE_LOG` is set.
- The start line names the installed release, or `dev` when the exe does not match `release.json` (every macOS build).
- HUD poll failures are logged once per distinct error, and the recovery once (`HUD poll: http status: 401`).
- Time uses the OS time zone. The server sends `at` (unix time) per forecast hour and the engine formats it locally.

## Differences from the web wallpaper

Same: shaders, palettes and reflections from the core, drop geometry, spill, breathing background, vignette, wave strip; HUD tags, lines, bars, status, warning/critical pulse, "link lost" after 65 s; ellipsis instead of overflow, PENDING separate from DEGRADED, memory and disk as `used/totalG`; clock, date, weather with `HH:00` hours and three days, mirrored corner. The HUD has its own contrast-safe palette instead of the scene accent.

Track title sits at 68% of the height and the artist in caps at 75%, hidden when stopped. Sources: on Windows GSMTC (`Windows.Media.Control`), then the station; on macOS Spotify and Music, then the station (`GET {server.url}/v1/player` on ha-bridge with the motion token). macOS has no public now-playing API (MediaRemote is closed to third-party processes since 15.4), so local players are read as described in [macOS players](#macos-players). Missing: artwork palette, HUD glitch, diagnostics overlay. A station with spectrum support sends 64 bands per 10 ms and the wave is built from them; older firmware sends only features, which move the drop while the wave stays flat. Blur differs slightly from CSS, fonts come from the system, spill renders at full resolution.

## macOS players

Spotify and Music are read inside the engine process. Never start a process to poll them: every `osascript` run registers with LaunchServices and WindowServer as a new application, and a two-second poll adds tens of thousands of registrations a day. A unit test rejects process launches in `media::apple`.

- Track changes, play, pause and stop come from the distributed notifications `com.spotify.client.PlaybackStateChanged` and `com.apple.Music.playerInfo`. They are observed with "deliver immediately", because AppKit may hold them back for an app that is not active, and Bulb never is. They arrive through the main run loop; the callback only parses the dictionary and hands it to the `bulb-apple-media` thread.
- Spotify sends position and duration (ms). Music sends `Total Time` (ms) and no position, so its notification triggers a read at once.
- Reads are Apple Events built with `NSAppleEventDescriptor`: no AppleScript to compile, no locale decimal comma, and unlike `NSAppleScript` they do not need the main thread, which draws. Each has a 2 s timeout. They are addressed to the pid that `NSRunningApplication` has just returned, not to the bundle id, so they cannot launch a closed player.
- A read happens at start, when drawing resumes, every 5 s while the player plays and every 30 s otherwise. It exists for seeks, which may come without a notification: the progress bar is wrong for at most about 5 s while playing. Between reads the position runs from the last sample. Whether the player is still open is checked every 5 s.
- A failed or timed out read keeps the last state. Error `-1743` (no Automation access, `NSAppleEventsUsageDescription`) hides that player, its notifications included, for 10 minutes and is logged once.

Two tests need a desktop session and are ignored by default. They only read; `running_players_answer` needs Automation access for the terminal:

```bash
cargo test -p wallpaper-engine --lib media::apple::events -- --ignored
```

## Code notes

- `engine.rs` owns the 100 Hz simulation, `Signal`, HUD panels and one `View` per screen; wallpapers draw into the shared render pass before the panels. The split did not change Bulb pixels: `snapshot --offline --no-clock` is byte-identical before and after.
- All wallpapers named in `[wallpaper]` are created at start and get every step even when no screen shows them, so moving a screen between wallpapers does not reset the simulation.
- Shader wallpapers build their pipeline with an explicit group 0 layout, so a shader may ignore the uniform. Validation errors are caught with `push_error_scope` and fall back to the built-in shader.
- `feed.rs`: 128 bands → `Spectrum` → 10 features, jitter buffer as on Android (prefill 8, max 40), 100 Hz core step.
- `audio/`: `Silent`, `StationSource` (`BM` protocol on port 8929 or relay `/v1/player/motion` with a bearer token; asks for `?bands=64`, takes v2 with bands and v1 with features), `wasapi::LoopbackSource` (default output, reopened when the device changes), `tap::TapSource` (macOS 14.2+), `sck::ScreenCaptureSource` (older macOS; 48 kHz stereo; 2×2 screen frames once a second only to keep the stream alive) and `select::Auto`, which sends `Input::Reset` on a switch.
- `audio/tap.rs` holds everything about the tap that needs no device (backend choice, ring, capture lifecycle over the `Hal` trait, restart and hint decisions); `audio/tap/coreaudio.rs` is the only file that calls Core Audio. The tap is a private, unmuted stereo global tap without the engine's own process, inside a private aggregate device that has no real device in it, so no microphone is opened and the output device is not touched. Private aggregate devices do not outlive the process that made them (`kAudioAggregateDeviceIsPrivateKey` in `AudioHardware.h`), so a killed engine leaves none behind.
- The tap's IOProc only copies samples into a preallocated lock-free ring as stereo; a full ring drops new frames. The `bulb-tap` thread does the FFT, logging and all Core Audio calls, so a call that waits for the permission prompt does not hold up the wallpaper. Release order is stop, IOProc, aggregate device, tap, also after a failed start.
- Once a second the thread compares the default output, its sample rate and the tap format with those at start, and the wall clock with the uptime clock (they drift apart during sleep). A difference rebuilds the capture. It is also rebuilt when something plays but no sound arrives: after 5 s without callbacks or 30 s of zeros, doubling up to 2 minutes, so a permission granted later works without a restart. Failed starts are retried after 2 s, up to 30 s.
- The tap exists only while another process plays (`kAudioProcessPropertyIsRunningOutput`, checked every 250 ms) and is closed 5 s after playback stops. A running tap makes `coreaudiod` hold `PreventUserIdleSystemSleep` for the aggregate device, so a permanent one would keep the Mac awake; check with `pmset -g assertions`.
- `AudioHardwareCreateProcessTap` and `AudioHardwareDestroyProcessTap` are looked up with `dlsym`: a direct call through `objc2-core-audio` links them strongly and the app would not start on macOS 13. `CATapDescription` is looked up by the Objective-C runtime.
- `audio/bands.rs` reproduces `wallpaperRegisterAudioListener`: Hann window of 2048, hop `rate/30`, 64 log bands 30 Hz–16 kHz, band peak amplitude normalised by the window sum, −60…0 dB → 0…1.
- Station bands are scaled to the level of local capture (`feed::StationLevel`). Pulsar computes its spectrum before software volume, while WASAPI and ScreenCaptureKit (not yet measured for the process tap) hear audio after system volume; on the shared −60…0 dB scale almost all station bands sat high and the wave was one wide hump. The band peak is tracked with instant attack and 2 dB/s release and all bands shift down so the peak sits at −26 dB. The correction only attenuates. `wallpapers/bulb/src/parity.rs` runs the same signals through both paths.
- Station v1 frames without bands draw no wave: bars synthesised from features looked like a fake spectrum.
- `select::Auto` decides on raw capture RMS (`Input::Level`), not on mapped bands: a band-peak threshold of 0.12 treated quiet music as silence. System audio turns on at −55 dBFS; the station takes over only when RMS over a full 1 s window is below −62 dBFS or capture sends nothing for over 1 s. With Spotify Connect on the station the computer is silent. Every switch is logged with reason and level.
- `media::station` keeps the last track and progress for 30 s on `/v1/player` errors, retrying with 2→4→8→15 s backoff.
- `host/`: `WindowedHost`, and `WallpaperHost` with one window per monitor, one shared wgpu device and one `View` per window. Once a second it polls `Desktop`: lock or display off pause everything, a fullscreen window blanks its own monitor, monitor changes, Explorer restarts or clock jumps after sleep rebuild the windows. Decisions are pure functions in `host/plan.rs`.
- `host/win.rs`: Progman gets `0x052C`; if WorkerW ended up inside Progman (Windows 11 24H2) the window becomes a child of Progman right under `SHELLDLL_DefView`, otherwise a child of WorkerW behind the icons. Styles `WS_CHILD`, `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`. Per-monitor DPI aware v2. The wallpaper pauses while the session is locked or the console display is off (`GUID_CONSOLE_DISPLAY_STATE`) and resumes on unlock. Lock is `WTSSessionInfoEx` `SessionFlags == WTS_SESSIONSTATE_LOCK` or a failing `OpenInputDesktop`: since Windows 10 the lock screen (LockApp) runs on the Default desktop, so `OpenInputDesktop` alone still succeeds while locked.
- Windows: after `adopt`, never touch the window through `Window::set_visible` or other winit setters that change flags. winit rewrites `GWL_STYLE` without `WS_CHILD` and `GetParent` starts returning the owner, so every poll saw a detached window and rebuilt everything. `adopt` shows the window itself and attachment is checked with `GetAncestor(GA_PARENT)`.
- The parent (Progman or WorkerW) must cover the monitor (`plan::parent_fits`). After an Explorer restart the WorkerW search may return a foreign or not yet sized window; the child gets clipped and the left column disappears. Such a parent is rejected with a log line and the rebuild retries on the next poll.
- Rebuilds log their reason; repeated status and error lines are logged once until they change (`logfile::ChangeLog`). Old surfaces, windows and views are freed and `device.poll` waits for the GPU so DX12 releases the swapchain at once.
- `host/mac.rs`: `kCGDesktopWindowLevel`, `canJoinAllSpaces | stationary | ignoresCycle`, `ignoresMouseEvents`. Occlusion comes from `WindowEvent::Occluded`. If `CGGetActiveDisplayList` is empty (displays asleep) the main monitor is used and windows are rebuilt after wake.
- macOS window positions are in points: winit reports a monitor position as points times that monitor's scale, while `with_position(Physical…)` divides by the window's scale. On a 2x built-in plus 1x external display the external window landed in the top-right quarter of the built-in one at half size. `plan::points_frame` divides by the monitor's own scale; Windows keeps physical coordinates.
- A monitor layout change applies only after it holds for 3 s (`plan::LayoutWatch`); while the main display sleeps, reports with fewer screens are ignored. Layouts are compared whole: display id, frame and scale (`plan::same_monitors`). After a night's sleep the count was the same but ids and frames differed, and the external window vanished.
- macOS wake and screen-parameter notifications rebuild the windows 3 s after the last event (`plan::EventWatch`).
- Each poll compares the window frame and the monitor under it with its screen (Windows: physical pixels, 2 px tolerance; macOS: points). The first mismatch repositions; a second one rebuilds. After sleep a Retina window on a 1x external monitor reported `5120x2880` against `2560x1440` and never matched, so both frames are converted to points. Failed rebuilds back off 1, 2, 4… up to 60 s; after 10 in a row the process exits with an error so launchd restarts it. `run --wallpaper` never exits with 0 except with `--seconds`; when the system closes the event loop it exits with 75.
- `lockscreen.rs`: `Schedule` aligns runs to the interval grid and survives clock jumps; `atomic_write` writes a temp file, `fsync`s and renames, so LogonUI never sees a half-written PNG. The lock screen caches the image by path: neither PersonalizationCSP nor `SetImageFileAsync` rereads a file overwritten under the same name. So every snapshot is a new `lockscreen-<unix>.png`, the CSP values are rewritten, and only after success are old files pruned (two kept; the file the policy points to is never deleted).
- `lockscreen --once` does not touch the lock screen while the session is locked: it logs `lock screen refresh skipped: session locked` and exits 0. Replacing the image while the lock screen is shown wakes the display and restarts the console-lock display timeout, so with the 5-minute task the display never slept. The image set during the last unlocked run is what the lock screen shows; `--out` and `lockscreen.path` still write while locked, they do not change the lock screen.
- A lock screen snapshot (`--no-clock`) hides only the large time and date; weather stays, Windows draws the time.
- Progress bar: port of `drawWave`/`timelinePosition` from `wallpaper.js`. On Windows `GetTimelineProperties` once a second, projected from `LastUpdatedTime` while playing. `media::Timeline` interpolates on monotonic time, smooths drift within −1.4…+0.6 s, freezes on pause and hides on track change or stop. `media::pick` takes the first playing source, else the first with a track (paused).
- macOS players (`media::apple`): see [macOS players](#macos-players). All media polls stop while nothing is drawn (session locked, display asleep, every screen covered).
- `install.rs`, `migrate.rs`: Task Scheduler XML (UTF-16 with BOM for `schtasks /XML`), LaunchAgent plist, Wallpaper Engine `config.json` lookup via Steam `libraryfolders.vdf`. The task uses the current user's SID from the process token; `USERDOMAIN`/`USERNAME` under OpenSSH give `WORKGROUP\user`, which schtasks does not map to a SID.
- Linking: `windows-targets 0.52` builds with `--cfg windows_raw_dylib` (annotation in `MODULE.bazel`), so the `windows_x86_64_gnu` import library is not needed.
- `pacing.rs`: each screen has its own `Cadence`; the next frame is due from the previous deadline, not from wake-up, so a timer late by a few ms does not eat frames. Pause, occlusion and rebuild reset it. Once a minute the log gets `wallpaper frames over 60s: [i] N fps, acquire avg/max, stalls` (a stall is `get_current_texture` over 20 ms).
- macOS: the process holds `NSProcessInfo.beginActivityWithOptions` (`UserInitiatedAllowingIdleSystemSleep`) until exit. The windows sit under the desktop, the system treats the app as invisible, and after a lock App Nap coalesced timers down to about 5 fps. The activity does not block display or system sleep.
- Measure fps on macOS only in a process started by LaunchServices (`open`) or launchd. A process from a background agent terminal gets coarse timers (a 33 ms sleep wakes 50 ms late) and shows about 10 fps on any build.
- HUD palette (`hud/palette.rs`): fixed OKLCH hues per role (background violet h ≈ 292°, drop blue h ≈ 225°, OK teal 180°, warning amber 75°, critical red 25°). Each role has a minimum lightness and a WCAG contrast target: text 4.5:1, graphics 3:1, empty bar part 1.8:1. `solve` raises L by binary search until the target holds over the background at `hud.opacity`; chroma drops when leaving sRGB, hue never changes. Above `SCRIM_LIMIT` (Y 0.06) a dark scrim appears with just enough alpha. OK, warning and critical stay apart under deuteranopia and protanopia simulation (OKLab distance > 0.08), checked by a test.
- Background adaptation: every 0.25 s `render/probe.rs` reads six pixel rows under the HUD panel and the clock column, then finishes the frame with a second pass (`LoadOp::Load`). The read is async (`map_async` after submit, picked up by the next `panels` call via `device.poll(Poll)`). Per panel the 98th percentile of luminance is used, so thin wave lines do not lift it but drop glow does. `Adapt` smooths it (0.5 s up, 1 s down) and quantises into `LEVELS` with 20% hysteresis, so text does not blink with the beat. On Metal a render pass (`render/probe.wgsl`) reads the drawable as a read-only storage texture into a `STORAGE | MAP_READ` buffer, because Metal does not give `TEXTURE_BINDING` on a drawable; DX12 and Vulkan use `copy_texture_to_buffer`. Without the needed usage the palette stays at `STATIC_LEVEL`. Snapshots read the probe synchronously (`Engine::settle`) and render twice. Cost on M3 Pro at 2560×1440: about +0.04 ms CPU per frame.
- `tests/hud_contrast.rs` (`#[ignore]`, needs `HUD_REPORT_DIR`) renders with and without HUD and reports real contrast per layout element.
- One wgpu backend by default: DX12 on Windows, Metal on macOS; otherwise both Vulkan and DX12 drivers load into the process. `WGPU_BACKEND=vulkan` switches. The font database is trimmed to the chosen families; when a title has characters they lack, the engine loads one system face that covers them (`text::SUBSTITUTE_STACK` sets the order).
- jiff needs `tz-system`, otherwise `TimeZone::system()` is always UTC. An unknown OS zone falls back to the fixed offset from `GetTimeZoneInformation`.
- Rendering uses a UNORM format, not sRGB, so colours match WebGL. `snapshot` warms up 600 steps and reads with 256-byte row alignment.
- The LaunchAgent starts the binary inside `Bulb.app` directly with `AssociatedBundleIdentifiers = home.bulb.engine`. Through `/usr/bin/open -W -a` launchd would watch `open`, and `KeepAlive.SuccessfulExit = false` would stop restarting a crashed engine.
- `pictures.rs` is the pure logic of macOS desktop pictures (names, rotation, refresh schedule, originals); `host/mac_pictures.rs` is the AppKit part. Rendering runs on a separate thread on the wallpaper's device; the picture is set on the main thread on the next poll.
- `saver.rs` registers `BulbSaverView` with `ClassBuilder`; `saver/lib.rs` calls it from `__DATA,__mod_init_func` so the class exists before `NSBundle` looks up `NSPrincipalClass`.
- Building `Bulb.app` does not need the Android NDK: `//platform/android:ndk.bzl` creates `@androidndk` only when `ANDROID_NDK_HOME` is set.
- GPU tests skip themselves without an adapter; with `BULB_REQUIRE_GPU` set they fail instead.
- macOS memory (M3 Pro, one 3456×2234 screen at 30 fps): footprint about 235 MB, down from 365 MB. About 110 MB is driver graphics pools that appear when rendering into a window drawable, independent of size. Another 90 MB stays while frames contain any blit or compute (`queue.write_buffer`, `copy_*`, dispatch). Therefore:
  - per-frame uniforms go through `render::ring::Uniform`: three `UNIFORM | MAP_WRITE` slots written while mapped (`MAPPABLE_PRIMARY_BUFFERS`; Metal memory is shared). DX12 and Vulkan keep one buffer and `write_buffer`;
  - the HUD probe reads every 0.25 s only while luminance leaves the hysteresis band (`Adapt::holds`), otherwise every 8 s. As a drawable copy it kept the pool alive (342 MB on two screens); a render-pass read has no blit (258 MB);
  - allocations from 1 MB use `mmap`/`munmap` (`alloc::Allocator`): xzone malloc kept freed panel pixmaps (about 40 MB) dirty.
  `CAMetalLayer` drawables are 28 MB per 3456×2234 screen, two per screen, because wgpu sets `maximumDrawableCount` to 2 and the layer accepts no fewer. Live heap is about 12 MB.
