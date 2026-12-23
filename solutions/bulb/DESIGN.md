# Bulb design

Why Bulb looks and behaves the way it does, and which rules a change must keep. Decision numbers refer to [DECISIONS.md](DECISIONS.md).

## Release conditions

1. **Honest source.** A dedicated music track gives the best control. Capturing an app also captures its other sounds. Without PCM, do not fake beat sync from metadata: a track title gives context, not hits.
2. **Same motion everywhere.** Display rate, number of screens and host type never change musical time. A new shape is a separate module.
3. **No hidden quality loss.** Budgets are checked at the requested physical size, rate, transparency and full effect set. A violation is measured and fixed, not hidden by lowering resolution, effects or frame rate.

## The gesture

The viewer must be able to follow one hit: hide colour, turn off glow, slow down four times, and it is still clear where the hit entered and where it went. Hits leave a path inside the film. Two close hits from opposite ends meet in one arc of light. The reference gesture: two hits 180 ms apart, travel time T = 380 ms, meet 280 ms after the first at s ≈ 0.737 along the path. On sustained vocals or strings the film keeps unfolding between hits.

Where this came from: three screen recordings of an existing speaker visualizer (60 s total, mono). Correlation between brightness and loudness in one of them almost vanished once its quiet ending was removed, so overall level only changes depth of light slowly, and a hit answers on one local part of the surface (decision 05). A study of 107 viewers explained only 15% of the variance in interest in water motion, so there is no universal ranking of subjects (water, fire, space); the first preset keeps a calm, recognisable silhouette and puts the novelty in the local gesture (decisions 07, 08).

Rejected for the first version: fluid simulation and volumetric ray marching (cost without proven need); a full 3D object with camera orbit (needs its own module). If the fold does not read as occlusion, the fallback is a deformable mesh of two ribbons on the same event timeline (decision 11).

## Audio analysis

The analyzer receives a PCM stream the host already selected. It does not try to tell music from speech: such a detector breaks rap, intros and vocal solos. The first audible hit must fire before any tempo is known. A long cello note keeps the film and the light moving. Dense mastering must not pin the object at maximum. When music stops, no internal metronome keeps beating.

- 100 steps per second (441 or 480 samples per channel). Two Hann windows with a shared right edge, 1024 and 2048 samples: the short one catches attacks, the long one steadies bass and timbre. Both look only backwards.
- Powers, not amplitudes, are summed across channels, so anti-phase bass does not vanish. Bands: low 30–160 Hz, body 160–4000 Hz, air 4000–16000 Hz.
- One slow loudness reference (90th percentile of the last 12 s, clamped to −48…0 dB, τ 1.5 s up / 8 s down) normalises all bands. Per-band AGC was rejected: it turns rustle into full bass.
- Silence gate opens above −64 dB and closes after 180 ms below −72 dB. After two seconds of silence the dynamic range is forgotten. The first attack after silence fires at once.
- Low hits: rise over two steps × absolute significance × share of bass, from the short window. Other attacks: a SuperFlux-style positive difference over 48 log bands (180 Hz–16 kHz) against the max of neighbouring bands two steps back, so vibrato does not trigger. Threshold is `min(0.85, max(θ₀, median + 3·1.4826·MAD))` over the last 100 steps; an event fires on the rising edge without waiting for the peak. Refractory 110 ms for impact, 65 ms for accent. When both fire within 40 ms there is one mechanical force plus the light detail.
- Tempo is a weak hint: autocorrelation of the onset envelope over 60–187.5 BPM, three consistent estimates to lock, confidence below 0.65 means the phase is ignored. The grid never creates events (decision 12).
- Section change: RMS difference of the last second against the previous four seconds of seven features; three checks in a row above 0.16 fire one event, repeat no sooner than 8 s and only after the difference fell below 0.09. It reacts 1–2 s late by design.

The response to absolute level is separate from the adaptive spectrum, because the adaptive part hides the difference between quiet and loud. For digital RMS level L in dBFS and source gain g (the known volume knob position for PCM taken before volume, otherwise 1):

```text
x = clamp((L + 60) / 54, 0, 1)^1.5 × g
target = 1 + 99 × k × x / (1 + (k − 1) × x)
```

k is 1–20, default 9. k = 1 is linear; larger k lifts quiet listening without a knee point. Smoothing: 120 ms up, 320 ms down. The response changes flow speed and deformation strength, never the opacity of the scene. At zero the motion stays at 1 and both phases keep turning (decisions 34–36).

## One behaviour on every surface

Before decision 38 the phone and the Wallpaper Engine wallpaper behaved differently on the same music: AGC and beat detection lived only in the wallpaper JS, ambient motion and palette writes only in Kotlin. Now adapters only turn their source into ten features and everything else runs in `Scene` with one `pipeline::TUNING` constant. There is intentionally no per-surface tuning.

| Surface | Source | Adapter work | Core call |
|---|---|---|---|
| Android | station features, 100 Hz | jitter buffer only | `bulb_controls` or `bulb_gap` every tick |
| Wallpaper Engine | 128 bands, about 30 Hz | none, bands go to `src/spectrum.rs` | `spectrum()` per frame, `step()` every 10 ms |
| Web player, Windows | PCM | none | `Analyzer`, `push_level` with absolute level |

`Conditioner` (`src/pipeline.rs`) runs on every live frame:

- AGC on features 0, 1, 2, 3, 6: envelope is the mean of the first four, target 0.3, gain 1–64, attack 0.117 and release 0.0247 per tick (the wallpaper v2 values 0.34 and 0.08 per WE frame, converted to 100 Hz). A source with fewer frames (30 per second from local capture) gets the same speed: gain and beat floor move by the number of ticks since the previous frame, at most 4. Below 2·10⁻⁴ the gain returns to 1 so silence is not inflated. Soft knee at 0.6. Station features already sit near the target, so their gain stays close to 1.
- Adaptive beat on low against a floating floor: `(low − floor)/(0.009 + 0.45·floor)` above 0.16, refractory 12 ticks. A source beat (from the station analyzer) is taken as is and also resets the refractory period, so there are no double beats. Adaptive accent on air or flux rise, refractory 15 ticks.
- Size pulse `0.09·low + 0.19·pulse`, decay `exp(−6·0.01)` per tick, written to `data[11].x`. `tide.wgsl` divides the surface coordinate by `1 + 0.043·bass + 0.044·motion.x + size`, so the drop grows inside the same disc; the viewport stays fixed (decision 39).
- Level for the response curve: absolute (`Analyzer::level`) for PCM hosts, otherwise `max(energy, 0.82·low)` after AGC times source gain.

Gaps are the same everywhere: `gap()` repeats the last frame without events for 50 ticks, then fades into ambient over 140 ticks (smoothstep). Ambient phases and section come from the track seed, FNV-1a of `title|artist|album`, which every surface builds the same way.

Palette (decision 40): three colours (cold, warm, middle), 1.5 s cross-fade, first frame of a session set at once. From artwork (48×48 RGBA on phone and wallpaper): hue histogram of 24 bins weighted by s²·v, up to three bins at least 45° apart, missing hues filled by shifting. Mean saturation below 0.06 counts as grey and keeps the fallback. Fallback: eight palettes (`palette::PALETTES`) picked by track seed, so a track without artwork gets the same palette on every surface. Music-driven hue rotation (`chroma`, default 1) happens only in the core.

`Look`: `chroma` 0–1 (1), `rays` 0–2 (1), `glow` 0–2 (1), `clarity` 0–1 (0.45), `optics` 0–2 (1), `reflections` 0–2 (1; 0 turns off background light everywhere).

Background reflections (`spill.wgsl`, decision 41): halo, ring at the edge, a pool of light under the drop, coloured haze and vignette; no textures, about 40 ALU operations per pixel, additive with alpha 0. The host gives geometry through `bulb_spill(uniforms, [cx, cy, radius, aspect])`. On Android the GL surface covers the whole Music area between toolbar and mini player, and the drop draws in a centred square viewport: a square container clipped the halo into a visible rectangle.

Conformance: `tests/fixtures/station.txt` (1200 ticks with two gaps) and `spectrum.txt` (quiet WE spectrum plus 60 ticks without data), generated by `tests/fixtures/make.cjs`. `tests/conformance.rs` checks that the `Scene` path and the C ABI path give byte-identical lines matching `*.golden`, that a quiet spectrum still moves the drop, and that a gap holds then goes ambient. `tests/conformance.cjs` runs the Wasm on the same fixtures (max deviation 5·10⁻⁵, golden rounding). On Android, `BulbTimelineTest` checks that the station fixture reaches the core as the same controls/gap sequence. Re-bless: `BULB_BLESS=$PWD/tests/fixtures cargo test -p bulb --test conformance`.

## Motion and light

The material is a procedural 2.5D model in the coordinates of the current pixel with two optical layers. Everything that depends only on time (sines, palette, node positions) is computed once per 10 ms step; the pixel does algebra, dot products and smooth masks.

- Hit envelope `F(t) = (t/0.060)·exp(1 − t/0.060)`: peak at 60 ms, fastest at the start. Decision 20 replaced an instant jump that the first HTML prototype had.
- A node travels the path in T (default 380 ms), then decays only in depth. Opposite-direction mode alternates entry side for impacts within 0.85 s. The meeting weight M of two crossing nodes raises the pearl colour of the thin edge and opens the far layer; it never raises overall brightness.
- Up to eight live trails are kept (decision 22): at a 110 ms interval and 800 ms life this covers analyzer overlap. The shader reads seven; the eighth slot holds the size pulse.
- On silence or invalid data events stop, remaining forces fade within 600 ms and the pose settles within 1.5 s. An epoch change dissolves old nodes in 120 ms without letting them finish their path.
- Composition: colour stays premultiplied; operator "front over back" is `C = Cf + (1−Af)·Cb`, opacity multiplies both C and A last, A = 0 means all zero. Do not apply hardware sRGB twice. The first prototype blends partly in encoded SDR; exact linear composition and HDR are open.
- Default: one pass, one bounded rectangle, one material, no depth buffer, no frame history, no full-screen blur, no reading the current target as a texture. Real refraction of the content under the layer is impossible without that content as an input.

## Resolution

The host sets the output size in physical pixels and a `renderScale` per view; drop size is a share of the view and does not change with scale. There is no fixed intermediate 1920×1080 canvas. Grid size per axis is `max(1, round(output × renderScale))`, halves rounded up, applied once to the whole canvas. Scale 1.0 is native and is the default; below 1 is an explicit preview mode, above 1 is supersampling filtered by output pixel area in linear premultiplied space. Changing sample count must not change silhouette thickness, phase or timing. Thin-line widths are in output pixels; widths in units of R stay proportional to the shape.

A scale change keeps the surface, prepares capacity outside the hot path, applies atomically at a frame boundary and keeps epoch, phase, trail ages and palette. Out of resources: reject with a reason and keep the old scale. Automatic downscaling is forbidden; a host may implement its own explicit policy (decisions 17, 18).

When the virtual canvas exceeds one texture and the host accepts tiles, all tiles use one time snapshot and one revision, axes and gradients come from the full canvas, tile edges come from shared pixel edges with one rounding, and each tile gets a margin of the filter radius plus two pixels for derivatives. Tiles reduce peak temporary memory, not total work. Uncompressed RGBA8: 8K is 126.56 MiB per frame, 16K is 506.25 MiB.

## Performance rules

- Native qualification is at scale 1.00. No hidden upscale, checkerboarding, lowered DPR or rendering the material into a small texture.
- The target rate is what the host asks for. Repeating one computed pose to reach a higher FPS does not count: at 180 Hz the state between 100 Hz steps is interpolated.
- Load never changes effects, layer count, colour precision or smoothing. Over budget: keep settings and report the measured violation. A failed allocation must not destroy a working scene.
- Do not redraw an unchanged frame when the host keeps its content. With no visible view and no data subscriber, stop timers, analysis and command submission.
- Zero allocations in the audio callback and in per-step DSP and motion after warm-up.

Targets that are still requirements, mostly unmeasured (RTX 5070 at 2560×1440 180 Hz is the only real bench so far):

| Bench | Scene | CPU per frame p95 | GPU p95 / p99 |
|---|---|---:|---:|
| RTX 5070, 1440p180 | Desktop | 0.12 ms | 0.35 / 0.65 ms |
| RTX 5070, 4K60 | Stage | 0.18 ms | 0.80 / 1.25 ms |
| Integrated GPU laptop, 1080p60 | Desktop | 0.25 ms | 1.20 / 2.00 ms |
| Mid-range Android 1080×2400, 60 Hz | Player | 0.35 ms | 1.50 / 2.50 ms |
| Browser on RTX 5070, 1080p60 | Web Overlay | 0.30 ms | 0.80 / 1.50 ms |

Audio step: p95 ≤ 0.30 ms on Windows, ≤ 0.50 ms on Android; analyzer memory with queues ≤ 2 MiB. Added power: 0.35 W phone at 60 Hz, 1 W laptop, 5 W desktop at 180 Hz. A regression of more than 5% in p95 CPU/GPU or energy above run-to-run noise blocks a change even inside the limit. Image comparison: same inputs and seed, native size, object area plus 4 px; across devices p99 per-channel error ≤ 1 8-bit code, max ≤ 3, edge shift ≤ 0.5 px. Visible noise, banding, alpha seams or jumps fail regardless of mean error.

## Audio sources

Three separate questions per source: who is playing, are PCM samples available, and when does a person hear them. A track title answers only the first. When the source is lost, never widen capture, switch on the microphone or jump to another player.

- Windows: process loopback with `INCLUDE_TARGET_PROCESS_TREE` (documented minimum build 20348; check activation even on newer builds). Track metadata comes separately from `GlobalSystemMediaTransportControlsSessionManager` by exact AUMID. A browser tree mixes all its tabs.
- Android inside an own player: Media3 `TeeAudioProcessor` works only on PCM, not in offload or passthrough, and the tee gives buffers ahead of output, so the host must map frames to output time. The Home app does not do this: it uses the station feature stream instead.
- Browser: a cross-origin resource without CORS gives silence by spec; there is no general access to system audio.

## Library shape

Rust for analysis, motion, runtime and bindings, WGSL for the material, wgpu for the portable path: one algorithm for native and Wasm, controlled buffers, builds without graphics. Risks are runtime size, shader compile time at start and compatibility with foreign graphics devices; if a backend fails, replace it behind the renderer, never rewrite the analysis (decision 10). Three integration depths: a ready widget, a layer in the host's wgpu scene, or data only. wgpu types stay out of the C ABI. A raw foreign texture pointer is never a universal handle; shared D3D12 resources need a dedicated adapter with fence pairs and LUID checks.

Time inside is monotonic; one analysis per source feeds any number of scenes and views. The sample time for a view is predicted display time minus audio output latency minus the view's own delay; never predict a hit, only extend known decays by up to 20 ms.

## Open

- The procedural material matches the art target only by eye; only a still concept exists.
- No viewer study of preference or fatigue.
- No measurement on integrated GPUs, mobile GPUs, in the browser on hardware, or with several outputs. No Android GPU profile; the reflection pass cost on a phone is an estimate (about 0.1 ms on an Adreno 7xx class GPU for a 1080×1300 hero).
- Hardware 8K/16K output, HDR, linear composition, projector latency and multi-machine sync are not done.
