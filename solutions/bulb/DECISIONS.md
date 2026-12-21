# Bulb decisions

Numbers are stable. Owner requirements take priority; proposed numbers are not experiment results until measured. Failed experiments stay in the log. Measurements are in [RESULTS.md](RESULTS.md), rules in [DESIGN.md](DESIGN.md).

## Spec 0.1–0.2

| # | Kind | Decision and reason | Revisit when |
|---|---|---|---|
| 01 | Requirement | Start with research and documentation; the product is independent of the recordings it studied | Implementation starts |
| 02 | Owner | The product is an embeddable library. Windows wallpaper and Kotlin stay as adapters; web, projector, precomputed data and a transparent layer are in scope | A new host needs its graphics contract checked |
| 03 | Requirement | Colour, background, intensity, opacity, effects, smoothing, animation type and bindings are configurable at runtime | Extend through modules, keep versioning |
| 04 | Requirement | Optimisation never lowers quality, resolution or rate behind the host's back; performance rules apply to every claimed mode | Every optimisation compares image and time |
| 05 | Observation | Three mono recordings were studied. Recomputing without the quiet ending removed most of the loudness/brightness correlation, so loudness drives slow depth and hits act locally | Longer material, local deformation, band labelling |
| 06 | Source | An old public description of a commercial visualizer reacts differently to low and mid; its current implementation is unknown | A new publication appears |
| 07 | Research | No universal ranking of visual subjects is justified by perception studies | Interest and comfort pilots, run separately |
| 08 | Author | First preset Tide keeps one whole drop; its own gesture is two trails meeting on the inner fold | Viewers cannot follow a hit or tire quickly: change local motion one variable at a time |
| 09 | Author | Ribbon and other alternatives prove independence from the sphere | A third party adds a module without touching the core |
| 10 | Design | Rust, wgpu, WGSL, C ABI, JNI, Wasm; one timeline, separate adapters | Prototypes, size, start time, profiles |
| 11 | Design | Analytic material, no full-screen history; local glow computed with the shape | If occlusion does not read, compare a mesh at the same budget |
| 12 | Design | 100 Hz analysis, two FFT windows, attacks before BPM; the grid only refines motion | Synthetic tests, 30 music excerpts, physical latency |
| 13 | Constraint | Metadata, audio and audible time are separate. System capture isolates an app or a process tree at best; a microphone does not replace missing access | Real source matrix per player version |
| 14 | Design | Preset values change live; the host owns permissions, limits and output; new effects get a cost estimate | Queue failures, budget violations, transitions |
| 15 | Estimate | Desktop bench found and memory and write load computed; performance targets not yet measured | Baseline and full profiles, thermal run |
| 16 | Requirement | Record observations, sources, decisions, tests and limits next to the claims | Every change |
| 17 | Owner | Resolution is an input and changes dynamically: `renderScale` per view. 0.25–2.0 is a starting proposal. Decision 04 still forbids hidden downscaling | — |
| 18 | Owner | Native 8K and 16K detail: the material is computed on the target grid, not upscaled from Full HD; tiles only when the host accepts them | Hardware output measured |
| 19 | Process | Source MP4s and working transcripts are not kept in the repository | — |

## Implementation

20. The first HTML prototype jumped the deformation on an attack. The library ramps each gesture to its peak in 60 ms.
21. One Rust core and one WGSL source for the native host and the browser; the web build reaches WebGL2 through Naga so the player works as a single offline HTML file. Built-in and user audio both go through PCM analysis. Switching Tide and Ribbon keeps the timeline.
22. Instead of dropping the oldest impulse on a third attack, keep up to eight visible trails: at 110 ms spacing and 800 ms life this covers analyzer overlap; external data at a higher rate hits the limit. The metric grid does not drive gestures because confidence on the three recordings was too low. Silence reset changed after the audio check ([RESULTS](RESULTS.md#audio-analyzer)).
23. The first stage left wallpaper, Android, long measurements and comfort open.
24. 0.1.1: the owner saw identical straight rays and an angular right edge in a recording. Dent masks became smooth exponential profiles and high-frequency radius wobble was reduced; transition width, trail brightness and bend now depend on position and music.
25. The light was too diffuse after the first fix, so local rays came back while the bright inner crest stayed. Extra maths costs about 20% of the pass.
26. `tests/light.cjs` was added to catch gross jumps (thresholds 5% and 3%); it checks the sequence of poses, not display drops.
27. 0.2.0: the owner still saw rays of equal length. One mask from 1.20 to 1.35 radii faded every trail the same way. Switched to optical fall-off from the local surface, with more length spread, a second thin trail and a separate `rays` parameter.
28. Automatic colour and multiple streams. The built-in track has almost no highs for 10 s and two user recordings had similar centroids, so too many poses matched. Slow reaction to balance, brightness and tonality plus accumulated bass-versus-treble attack difference now turn the palette and the back layer. A user RGB turns auto-rotation off.
29. 24 triangles around the circle replace painting empty corners. Over 48 frames at 512² nothing outside changed and the max difference was 1/255.
30. Windows got process-tree capture without automatic whole-system capture, separate metadata and a transparent layer for a shared device. Android got Rust static libraries and two embedding paths. Real APK, wallpaper project and devices remained to be checked.
31. 0.2.1: two strips from one angular profile still gave equal thin spikes. Both were replaced by broad asymmetric patches in surface coordinates and soft light from the inner fold; the `rays` name stays in presets. Length checks missed the defect, so `tests/rays.cjs` now compares each direction with its neighbours at ±2°.
32. 0.2.2: after feedback about a solid sheet of light, broad patches went down to 55% and base glow from 0.11 to 0.064. A separating reflected arc, a grazing edge highlight and fold intersection light were added, driven by `optics`. Old presets still load.
33. A licensed 30 s excerpt (HONEYMOAN, Too Much) became the loud-master test case. It is not shipped.
34. 0.3.0 separated absolute source power from the adaptive spectrum. A −16 dBFS ceiling saturated 97.3% of steps on Too Much; the normalised −60…−6 dBFS scale with exponent 1.5 brought that to 2.94%. Mute keeps motion, pause freezes the frame.
35. 0.3.1: the linear response was weak at quiet listening; a two-segment curve snapped to its middle point, so it became one normalised hyperbola driven by relative slope. Minimum softness of the colour arc went from 0.019 to 0.026.
36. 0.3.2: bounds 1–100 instead of 5–95; k = 9 and temporal smoothing kept; both phases keep moving in silence.
37. A demo video was rendered from a 30 s preview at player volume 25%, 1440×1440, 60 fps, with the source AAC copied untouched. Scripts and media stay outside Git.
38. Phone and wallpaper behaved differently on the same music. AGC, beats, ambient and palette rotation moved into `Scene` with one `TUNING`; adapters only produce ten features. Wallpaper v2 numbers were converted to 100 Hz ticks. Station features barely change after AGC because their envelope already sits near the 0.3 target.
39. Wallpaper v2 grew the viewport on hits; the phone did not. The core now computes the size pulse into `data[11].x`; the eighth trail slot went to it, so at most seven trails show. The 256-byte block and the C ABI snapshot layout did not change.
40. Artwork palette extraction, eight fallback palettes, transitions and hue rotation moved into the core; `androidx.palette` is gone. Hosts pass 48×48 pixels and a track key. ABI 2 adds `bulb_gap`, `bulb_look`, `bulb_palette`, `bulb_track`, `bulb_artwork`, `bulb_spill`.
41. Background light is a separate pass (`spill.wgsl`), not part of `tide.wgsl`: the drop is scissored to its square and the wallpaper needs the whole screen. No textures, additive, on by default everywhere.
