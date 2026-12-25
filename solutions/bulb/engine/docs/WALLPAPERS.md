# Wallpaper engine and wallpaper API

| Crate | Directory | Contents |
|---|---|---|
| `wallpaper-engine` | `core/` | engine core, `Wallpaper` trait, registry, `shader` wallpaper and wallpaper packages |
| `bulb-wallpaper` | `wallpapers/bulb/` | Bulb as a wallpaper; the only crate that depends on `bulb` |
| `bulb-engine` | `.` | the app: `main.rs`, screen saver, `registry()` = core + Bulb, default `bulb` |

The core builds and tests without `bulb` (`bazel test //solutions/bulb/engine/core/...`). `core/src/audio/features.rs` is a copy of `bulb::spectrum` and `bulb::audio::{band_edges, band_level}`; `engine_features_match_bulb_spectrum` in `bulb-wallpaper` checks they stay bit-identical.

The core does not know what a wallpaper draws. It owns desktop hosting (`host/`), lock screen and screen saver (`lockscreen.rs`, `pictures.rs`, `host/mac_pictures.rs`, `saver.rs`), the render loop and pacing (`engine.rs`, `pacing.rs`, 100 Hz `feed::Clock`), audio and the shared `Signal` (`audio/`, `feed.rs`), now playing (`media.rs`, `media/`), weather, place and time (`geo.rs`, `fetch.rs`, `time.rs`), the HUD (`hud/`, `render::PanelLayer`), and config, log, install and signed self-update (`config.rs`, `logfile.rs`, `install.rs`, `update.rs`; the attestation check is `packages/rust/release-provenance`).

## `Wallpaper` trait

```rust
pub trait Wallpaper {
    fn name(&self) -> &str;
    fn step(&mut self, controls: Option<[f32; CONTROLS]>, signal: &Signal);
    fn set_track(&mut self, key: &str, energetic: bool) {}
    fn accent(&self) -> [f32; 3] { DEFAULT_ACCENT }
    fn attach(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat)
        -> anyhow::Result<usize>;
    fn detach(&mut self, slot: usize);
    fn resize(&mut self, slot: usize, viewport: Viewport) {}
    fn encode(&mut self, slot: usize, queue: &wgpu::Queue,
              encoder: &mut wgpu::CommandEncoder, frame: &FrameContext) {}
    fn render(&mut self, slot: usize, queue: &wgpu::Queue,
              pass: &mut wgpu::RenderPass<'_>, frame: &FrameContext);
}
```

1. `Registry::build(name, &config)` creates each wallpaper named in `[wallpaper]` at `Engine` start; each reads its own config section.
2. `attach` runs per screen (window, saver view, offscreen snapshot frame) and returns a slot; GPU resources are kept per slot and freed by `detach`. An `attach` error is logged and that screen gets the registry default.
3. `step` is a fixed 10 ms step. `controls` are the ten audio features (`None` when the buffer is empty), `signal` is the shared signal after the step. Snapshots warm up 600 steps through the same `step`.
4. `resize` runs before a slot's first frame and on size or DPI change.
5. `encode` runs every frame before the shared pass, for offscreen targets. `render` draws into a pass the core opened with a black clear; the core then draws HUD, clock and track panels into the same pass (every 0.25 s the pass splits in two to read background luminance under the panels). Lock screen snapshots and saver frames use the same path.
6. `accent` is visible to package shaders; the HUD has its own palette.

`FrameContext`: `viewport` (pixels and DPR), `now` (monotonic seconds), `scene_time` (simulation time including the fraction of the current step), `signal`, `progress` (share of the track played, or `None`). `Signal`: `bands` (64 smoothed bands 0..1, the same wave Bulb draws), `level`, `low` (bands 0–7), `mid` (8–31), `high` (32–63), `beat` (1 on a bass burst above the moving average, then ×0.9 per step), `live` (features arrived this step).

Built-in wallpapers are Rust in the process; packages are only WGSL and data, with no scripts. Everything a wallpaper needs comes through `FrameContext`, and platform code stays in the core.

## Registry and config

```toml
[wallpaper]
name = "bulb"
dir = "/path/to/wallpapers"

[wallpaper.screens]
"DELL U2720Q" = "shader"
"LG HDR 4K" = "aurora"
"Built-in Retina Display" = "/path/to/echo"
```

`name` is the default; `screens` maps a winit monitor name to a registry name, a package name in `dir`, or a package path (absolute or containing `/`). `dir` defaults to `wallpapers/` next to `engine.toml`. A wallpaper used on several screens is created once and shares its simulation. A registry entry declares its own config section (`Entry::with_section::<T>("scene")`); `Registry::load` rejects unknown sections and fields. New built-in wallpaper: a crate with `Entry::new(name, build)`, registered in `registry()` in `src/lib.rs`. An old `engine.toml` without `[wallpaper]` gets Bulb.

## Shader wallpaper

A WGSL fragment shader with entry `fs_main`. The core prepends `src/wallpaper/shader/prelude.wgsl`: a full-screen triangle, the `wallpaper` uniform and `band(i)`.

```wgsl
struct Wallpaper {
    resolution: vec2f,
    time: f32,
    dpr: f32,
    levels: vec4f,
    pulse: vec4f,
    accent: vec4f,
    bands: array<vec4f, 16>,
}
```

`levels` = level, low, mid, high; `pulse` = beat, live, progress (−1 without a track), scene_time. Without `[shader] file` the built-in `default.wgsl` is used. A file that does not load or fails wgpu validation is logged and the built-in shader is drawn. The file is read at start.

## Wallpaper packages

A package is a directory with `wallpaper.toml`, WGSL shaders and images, read at start without a rebuild. Examples: `wallpapers/packages/aurora` (one pass, parameters, procedural noise) and `wallpapers/packages/echo` (a trail through a half-resolution feedback target).

```toml
name = "Echo"
accent = [1.0, 0.45, 0.2]

[params]
decay = 0.94
drift = [0.0, -0.0015]

[[texture]]
name = "grain"
noise = 64
seed = 3

[[texture]]
name = "photo"
image = "photo.png"

[[target]]
name = "trail"
scale = 0.5
feedback = true
format = "rgba16float"

[[pass]]
shader = "trail.wgsl"
target = "trail"
inputs = ["trail", "grain"]

[[pass]]
shader = "screen.wgsl"
inputs = ["trail"]
```

- `params`: a number or 2–4 numbers, seen as `params.<name>` of type `f32`, `vec2f`, `vec3f` or `vec4f`.
- `texture`: a PNG inside the package (up to 4096 per side) or deterministic RGBA noise (`noise` side up to 1024, `seed`).
- `target`: offscreen target, `scale` in (0, 1] of the screen, `rgba16float` (default) or `rgba8unorm`. `feedback = true` gives two textures swapped every frame: a pass sees the previous frame until someone writes the target this frame, then the current one. Without feedback a target is readable only after the pass that writes it. New targets are zeroed.
- `pass`: up to 8 in order; all but the last write a `target`, the last draws to the screen under the HUD panels. Up to 8 `inputs`.

| Binding | Name | Content |
|---|---|---|
| 0 | `wallpaper` | time, screen resolution, `Signal`, accent, progress |
| 1 | `params` | manifest parameters |
| 2 | `canvas` | `vec4f(width, height, 1/width, 1/height)` of the pass target |
| 3, 4 | `clamp_sampler`, `repeat_sampler` | linear samplers |
| 5… | names from `inputs` | `texture_2d<f32>` |

`canvas_uv(pos)` converts `@builtin(position)` into the pass target's UV. Load-time checks: no extra manifest fields, names are WGSL identifiers not taken by the prelude, paths stay inside the package, the pass graph is valid, every shader passes the naga parser and validator. Any error is logged and the screen gets the default wallpaper; the engine never crashes. A GPU pipeline failure falls back through the `attach` error.

Hot reload: once a second the engine compares size and mtime of package files (two levels deep). A change reloads the package and rebuilds GPU resources before the next frame; an invalid new version, including one the GPU rejects, keeps the old one.

Tests: `core/tests/packages.rs` (`//solutions/bulb/engine/core:package_test`): deterministic snapshots of both examples, fallback on broken packages, feedback accumulation over 90 frames, reload. Snapshot tests skip without a GPU.

## Names

Installed names stay as they are: crate and binary `bulb-engine`, directory `solutions/bulb/engine`, tasks `Bulb\Wallpaper` and `Bulb\LockScreen`, `%LOCALAPPDATA%\Programs\Bulb`, `%APPDATA%\bulb\engine.toml`, `/Applications/Bulb.app`, LaunchAgent `home.bulb.engine`, `Bulb.saver`, `~/Library/Application Support/bulb`. Self-update looks up `ghcr.io/proflyder/bulb-engine-windows` and `bulb-engine.exe` by provenance subject name, macOS TCC is tied to `home.bulb.engine`, and the logon provider checks its DLL with `bulb-engine verify-release`. Renaming any of them needs a two-phase release with both names live, and a mistake would leave installed machines without updates. The neutral name for a future rename is `backdrop` (`solutions/backdrop`, binary `backdrop`, `home.backdrop.engine`). The core keeps these names (`config::APP_DIR`, `install::AGENT_LABEL`, `update::ENGINE_IMAGE`) because it both installs and updates the app.
