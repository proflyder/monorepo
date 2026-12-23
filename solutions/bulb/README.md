# Bulb

Bulb is a music visualizer library. It takes PCM or ten precomputed features per 10 ms and draws one scene: a translucent drop whose edge is pressed in by low hits and whose inner fold carries the light. The first material is Tide (`shaders/tide.wgsl`, called «Перелив» in the Russian UI); Ribbon (`shaders/ribbon.wgsl`) is a second material that proves new shapes plug in without touching analysis. One Rust core drives every surface: the Android Music tab, the native wallpaper engine, the Wallpaper Engine web wallpaper, the browser player and the Windows test host.

Source version 0.3.2. Design rules and why they were chosen: [DESIGN.md](DESIGN.md). Decision log: [DECISIONS.md](DECISIONS.md). Measurements: [RESULTS.md](RESULTS.md). Art target (a still, not a frame of the renderer): [concept.png](concept.png).

| Part | Build | CI |
|---|---|---|
| Rust core (`src/`, `Cargo.toml`) | root Cargo workspace member; Bazel `//solutions/bulb:bulb`, staticlib `:bulb_static`, header `:c_api` | unit `bulb`: `unit_tests`, `motion_tests`, `conformance_tests`, `abi_test` (`tests/abi.c` against the staticlib), `clippy`, `rustfmt` |
| Android (`android/`) | `//solutions/bulb/android:bulb`: `Motion`, `BulbLayer`, GLSL in `assets/bulb/`, JNI `libbulb_bridge.so` | unit `bulb-android`: `jni_test`, `apk_test` |
| Native wallpaper (`engine/`) | `//solutions/bulb/engine:bulb-engine`, see [engine/README.md](engine/README.md) | unit `bulb-engine` |
| Web (`web/`, `build.cjs`, `tests/*.cjs`) | manual, below | none |
| Wallpaper Engine (`wallpaper/`) | `node wallpaper/build.cjs`, see [wallpaper/README.md](wallpaper/README.md) | none |
| Windows test host (`native/`) | separate Cargo project with its own `Cargo.lock`, excluded from the workspace | none |

```sh
mise run test bulb
mise run test bulb-android
cargo test -p bulb --locked
```

CI never runs the browser tests, the Windows host, a physical Android device or GPU benchmarks.

## Android and the station feature stream

The phone never gets PCM. Pulsar's `pulsar-motion` runs `bulb::audio::Analyzer` on the Sendspin PCM before software volume and serves ten features per 10 ms on `GET /v1/motion` (port 8929). `ha-control` in `solutions/ha-bridge` relays it as `GET /v1/player/motion` (`application/x-bulb-motion`). The app buffers frames (`MotionFrames`), feeds them to `Motion.external()` (`bulb_create(0,0)`) and calls `bulb_gap` on a tick without a frame. It also sends the track key and 48×48 artwork pixels; palette, hold and ambient motion are computed in the core. App side: [projects/mobile/android/README.md](../../projects/mobile/android/README.md); protocol: [pulsar-motion](../../projects/station/pulsar/docs/architecture.md#pulsar-motion).

The JNI library is built from source: the core as a staticlib for `aarch64-linux-android` and `x86_64-linux-android` (`rules_rust`), linked with `src/main/cpp/bridge.c` by the NDK from `MODULE.bazel` into `libbulb_bridge.so` with 16 KB page alignment and hidden Rust symbols (`-Wl,-z,max-page-size=16384`, `-Wl,--exclude-libs,ALL`). No prebuilt `.a` lives in Git. Without `--config=android` the target only carries Kotlin and shaders; the `.so` joins the APK for the ABIs in `--android_platforms` (today `arm64-v8a`). `jni_test` checks ELF machine 183/62 and the exported `Java_app_bulb_Motion_*` symbols; `apk_test` checks the fixture APK contents. Neither runs on a device.

`android/BulbView.kt` (WebView widget) is not in the Bazel target: it needs `Bulb-View.html` from the web build. The Gradle files, `android.ps1` and `package.ps1` are kept for building outside the monorepo; both scripts expect a local `solutions/bulb/target`, so run them with `CARGO_TARGET_DIR=target`. `package.ps1` only packs files that already exist and fails if one is missing.

## Web

From `solutions/bulb`, with the `wasm32-unknown-unknown` target and `naga-cli` 31.0.1 installed:

```sh
CARGO_TARGET_DIR=target node build.cjs
```

PowerShell: `cmd /c "set CARGO_TARGET_DIR=target&& node build.cjs"`. The variable is required: Cargo in the monorepo writes to the root `target/`, while `build.cjs` reads `solutions/bulb/target/wasm32-unknown-unknown/release/bulb.wasm`. Output goes to `dist/` (ignored by Git): `Bulb-Player.html` (offline player), `Bulb-View.html` (transparent widget for a WebView), `bulb.mjs` (ES module with embedded Wasm and GLSL), compiled GLSL.

After changing `shaders/*.wgsl`, run `BULB_WRITE_GLSL=1 cargo test -p bulb-wallpaper glsl` from the repository root: it writes the GLSL into `android/src/main/assets/bulb/`. Without the variable the same test fails when the files differ. That directory is the only generated GLSL in Git, and the wallpaper build reads it too. `naga-cli` 31.0.1 and the `naga` 31.0.1 crate (`back::glsl`, ES 300, default options) produce identical bytes.

Browser checks (need `playwright-core@1.66.0` and Chrome; they test software WebGL2 output, not display frames):

| Test | Checks |
|---|---|
| `tests/player.cjs [files...]` | repeat frame at 1.06 s, change at 2.78 s, alpha at 9.5 s, event boundaries, seeking |
| `tests/widget.cjs` | style export/import, old styles get `optics=1` and `slope=9`, invalid values rejected without partial apply, 44.1/48 kHz PCM |
| `tests/curve.cjs` | response curve for `k = 1, 5, 9, 20`, reset to 9, writes `dist/Response.png` |
| `tests/volume.cjs` | mute and back, pause, digital gain, 1–100 response |
| `tests/tracks.cjs` | streamed and precomputed poses match, palette angles |
| `tests/disc.cjs` | 24-triangle disc against the full-screen `reference.vert`, at most 4/255 apart, nothing changes outside the circle |
| `tests/light.cjs` | 2×2400 frames: mean RGBA change per frame under 5%, outer field under 3%, transparent border |
| `tests/rays.cjs` | extra alpha 22 px outside the edge in 360 directions; each direction against its neighbours at ±2°, peak at most 8/255 |
| `tests/stress.cjs` | 6000 `BulbView` updates without WebGL errors or context loss |
| `tests/conformance.cjs` | the wallpaper/web Wasm against the golden fixtures |

`bulb.mjs`: `createBulb(canvas)` resolves to a WebGL2 instance that owns the canvas context; `createAnalyzer(rate)` runs in a Worker. Feed `pushFeatures(features, level)` per step and call `renderLive(fraction)` per display frame, or pass a whole track with `setTrack(frames, levels)` and call `render(seconds)`. Wallpaper Engine input is `pushSpectrum(bands128)` plus `step()` every 10 ms and `pushGap()` for a missing frame. The widget switches to idle after 130 ms without input.

## Integration contract

Every host turns its source into one frame of ten values in 0..1, in this order: low, body, air, energy, tone, brightness, flux, impact, accent, section. Everything after that (AGC, beats, palette, gaps, ambient) is the core, so all surfaces behave the same on the same music; see [DESIGN.md](DESIGN.md#one-behaviour-on-every-surface).

- **Rust.** After each `Some(v)` from `Analyzer::push`, call `scene.push_level(v, analyzer.level())`. External features without a level go through `scene.push(v)`. A tick without data is `scene.gap()`. Push every 10 ms, silence included, or the core clock stops. Track and loudness: `set_track`; artwork: `set_artwork`; explicit palette: `set_palette`; style: `look`.
- **C ABI 2** (`include/bulb.h`, `bulb_abi_version() == 2`). Serialize calls on the thread that created the session; at most 16 sessions per thread; `bulb_pcm` and `bulb_sample` never allocate. Errors: −1 bad arguments, −2 stale or foreign handle, −3 time outside history, −4 grey artwork (palette unchanged). `bulb_create(rate, channels)` takes 44100/48000 Hz, mono or stereo; `(0,0)` accepts only `bulb_controls`. `bulb_source_gain` (0..1, survives reset) is only for PCM taken before the volume control; leave it at 1 when the PCM already has volume applied. `bulb_latest` returns the last step only, so events between two reads are lost; `bulb_sample` reaches the last step and the 50 before it. There is no symbol for `slope`; C, Android and the Windows host use 9.
- **Android.** Create, feed, sample and close `Motion` on one dedicated thread (sessions are thread-local), then hand snapshots to the GL thread. One `BulbLayer` per GLES 3 context; the host owns the framebuffer, viewport, clear and GL state restore. `BulbLayer.spill` draws the reflection pass from `Motion.spill`. The palette is written by the core; the host does not touch those slots.
- **Windows host / wgpu.** `native` exposes `Layer::new(device, format, Material::Tide | Material::Ribbon)` for a shared wgpu 24 device: one layer per independent view, one encode per layer between submits, `Bgra8Unorm` or `Rgba8Unorm`, SDR, premultiplied alpha. The host owns the device, targets, submit order and device loss.

### Snapshot block (256 bytes)

Sixteen `vec4<f32>`. `bulb_sample` and `Scene::sample` return it; it is binding 0 of `tide.wgsl`.

| vec4 | Floats | Content |
|---|---|---|
| 0 | 0–3 | aspect, flow phase (wrapped at 200π), smoothed response 0.01–1.00 (Web multiplies by intensity), alpha (1 in the core; Web multiplies by opacity) |
| 1 | 4–7 | low, body, air, energy |
| 2 | 8–11 | tone, brightness, section × drive, high accent |
| 3 | 12–15 | left and right entry envelopes, trail weight, palette angle (rad) |
| 4–10 | 16–43 | up to seven trails: position along the path, strength, direction, width |
| 11 | 44–47 | size pulse, 0 (so the trail loop skips it), reflections strength, unused |
| 12–14 | 48–59 | cold, warm and middle colours in display-encoded 0..1; the `w` slots carry low, mid and high deltas |
| 15 | 60–63 | rays code 0.5 + 0.5 × rays, glow, clarity (all from `Look`), far-layer phase (wrapped at 200π) |

`bulb_spill` copies the block, writes `cx, cy, radius, aspect` (target NDC, radius in half-heights) into vec4 4 and zeroes vec4 5–10.

## Windows test host (`native/`)

A standalone Windows x64 player on the same core and `tide.wgsl`, with wgpu 24.0.5 and winit 0.30.12 pinned in `native/Cargo.lock`. Build from the repository root with the `x86_64-pc-windows-gnu` target and GNU binutils (`dlltool`, `as`) on `PATH`; output goes to `solutions/bulb/native/target/`, not the root `target/`.

```powershell
cargo build --release --locked --manifest-path solutions/bulb/native/Cargo.toml
.\solutions\bulb\native\target\release\bulb-native.exe --smoke
.\solutions\bulb\native\target\release\bulb-native.exe --bench
.\solutions\bulb\native\target\release\bulb-native.exe --pid 1234
.\solutions\bulb\native\target\release\bulb-native.exe "C:\Music\track.wav"
```

No argument plays the silent 12-second étude (`src/study.rs`) in a loop. A WAV (mono or stereo, 44.1/48 kHz, up to 10 minutes) is decoded into RAM, about 22 MiB per minute at 48 kHz. `--pid` captures the process tree through Windows process loopback; there is no fallback to the endpoint or the microphone, all sounds of that tree arrive together, and after 40 ms without packets analysis continues on zeros. `--smoke` checks the native path and two non-native scales and is the only mode that reads frames back. `--bench` times the off-screen pass with GPU timestamps; it is not FPS, display latency or DSP cost. Keys: F11 fullscreen, Esc quit, `+`/`−` scale by 25 points within 25–200%, `0` back to 100%.

At 100% the scene draws straight into the surface. At other scales an extra texture is recreated only when size or scale changes; upscaling is bilinear, downscaling averages area in linear RGB (`resample.wgsl`).

## Code notes

### Core (`src/`)

- `lib.rs`: call `Scene::push` exactly once per 10 ms, never per display frame. Phases accumulate and `sample` takes time in `f64`; the `f32` snapshot gets them modulo 200π, so every shader rate of `t` and `slow` must be a multiple of 0.01 (a unit test reads the shaders). Smoothing runs at the audio step rate with fixed 12/32-step constants, not in `render()`. `slope` is the ratio of the initial slope to the linear one: one rational curve without a knee, k = 1 is exactly linear. Local reference levels keep contrast on compressed masters. Drum phrasing shifts the flow through a decaying integrated impulse, so a new attack does not jerk the orientation. The back layer moves on its own clock driven by spectral flux. `sample` only reads: for interpolation pass the frame `ceil(t*100)`. All live trails are kept; the eight strongest go to the pixel shader. Palette hue rotates around the neutral axis once per view; restore the base RGB triples before every call so grey stays grey.
- `audio.rs`: causal stereo analysis, 10 ms step, no allocation in `push`/`hop`. The host recreates the analyzer on stream breaks. One complex FFT of L+iR: opposite bins cancel the cross terms, so anti-phase stereo bass survives; the periodic Hann window has a square sum of 3N/8. Band powers integrate fractional edge bins, including bands narrower than one bin. The tempo grid (phase in cycles, period in steps) is advisory: the beat detector never waits for it and it never creates beats. Lag peaks use overlap-normalised correlation, phase is fitted within ±30 ms, and the current period wins between competing harmonics. Ignore phase below confidence 0.65. `level()` is the absolute level of the last step, independent of the adaptive reference. A 500 ms kick with a 45 ms decay spends exactly 180 ms below the gate: the grid hides at once, but interval evidence survives pauses under one second.
- `ffi.rs`: data-only interface. `unsafe` contracts: `bulb_pcm` reads `frames * channels` aligned floats; `bulb_controls` reads 10; `bulb_latest` writes into aligned, valid, non-overlapping arrays; `bulb_sample` writes 64 aligned floats.
- `study.rs`: the 12-second test étude; frame stamps are right edges.
- `wasm.rs`: flat Wasm bridge; each instance owns its buffers and no pointer reaches JS.

### Shaders

- `tide.wgsl` is the single source for wgpu and, through Naga, WebGL2; colours are display-encoded on output. 24 triangles around the circle bound the work; the analytic film and anti-aliasing do not depend on them, and `vs_main` stays for hosts that draw three vertices. A bell on the unit circle avoids a shoulder where a dent meets the film. Broad light patches slide over the surface with independent tangent and normal sizes, so there are no angular spokes or line primitives. Two opposite local vortices bend the membrane into a turning fold.
- `ribbon.wgsl` does not depend on the drop shape or the audio source.
- `spill.wgsl` is the background light pass, separate from `tide.wgsl` because the drop is scissored to its square while the wallpaper needs the whole screen.

### Android (`android/`)

- `Motion.external()` forbids `push`; the host sends `controls` every 10 ms.
- `bridge.c`: Kotlin passes zero-padded storage even for mono, so a stale channel count cannot make native code read past the Java array.
- `BulbView`: UI thread only, a dedicated WebView, no network or storage permission. `push` takes 10–100 ms of signed little-endian PCM; on `false` retry later.

### Web

- `engine.js`: run the analyzer in a Worker, never in the audio callback; `onFrame` gets a borrowed view, copy it before returning. Each instance has its own scene, GPU bindings and transport cursor. Render once per display frame with the interpolation fraction between the last two steps.
- `player.js`: clock readings may be quantised or late by milliseconds, so the player keeps a smooth display timeline and re-anchors to audio after a stop.
- `worker.js`: the built-in track is rendered to PCM and goes through exactly the same analysis as user audio.

### Windows host (`native/`)

- `gpu.rs`: readback is off-screen only; presentation never waits for a GPU readback.
- `loopback.rs`: a borrowed blob on the stack must not be freed with `PropVariantClear`. Some muted sources stop sending packets instead of sending zeros.
- `metadata.rs`: call from an MTA thread, never from a render or audio callback. AUMID and process id are different identities; there is no fallback to the current session.
- `music.rs`: decode once, keep I/O and analysis out of the audio callback. On resume, stale attacks are skipped instead of analysing minutes of history in one frame.
- `resample.wgsl`: the texture decodes sRGB before filtering; the pass is skipped at 1x. Exact box integration over up to three texels per axis at 1–2x.
