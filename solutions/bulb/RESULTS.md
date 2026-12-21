# Bulb measurements

What was measured, on what, and what it does not cover. No GPU run exists for 0.3.2: it changed the DSP response curve, not the render pass. A new run is `bulb-native.exe --bench`, recorded here with its version.

## GPU pass, RTX 5070

Windows x64, Vulkan, wgpu 24, release, `bulb-native.exe --bench`. One native-size texture per size, one render pass with clear and premultiplied blending, heavy material limited to a centred square with the side of the output height. 40 warm-up and 120 measured passes over different states of the 12-second étude, 100 ms apart, without waiting for the display. Time between GPU timestamps at the start and end of the pass, in ms. Excludes CPU command recording, queue, audio, uniform upload, compositor and panel; this is not FPS, end-to-end latency, power or real 8K/16K output.

| Version | 2560×1440 | 3840×2160 | 7680×4320 | 15360×8640 |
|---|---:|---:|---:|---:|
| 0.1.0 (3 runs) | 0.1013–0.1016 | 0.2265–0.2266 | 1.0187–1.0329 | 3.7642–3.8116 |
| 0.1.1 | 0.1211 | 0.2739 | 1.2313 | 4.6227 |
| 0.2.0 | 0.1167 | 0.2646 | 1.1504 | 4.3021 |
| 0.2.1 | 0.1150 | 0.2553 | 1.1401 | 4.1830 |
| 0.2.2 | 0.1319 | 0.2961 | 1.3061 | 4.8679 |
| 0.3.0 | 0.1330 | 0.2995 | 1.3076 | 5.0452 |
| 0.3.1 | 0.1318 | 0.2985 | 1.3115 | 4.9016 |

All values are p95. 0.3.0 had a single 8.77 ms outlier at 8K with no known cause. The 24-triangle disc (0.2.0) lowered 4K p95 from 0.3177 to 0.2577 ms before the rhythmic phase was added.

Repeatability: after the scale sequence 100/75/150/100% the frame at 1.06 s repeats its lit-pixel count and RGB sum. Equal sums are not a bitwise comparison.

## Background reflections

18.12.2026, headless Chrome, ANGLE Metal, Apple M3 Pro, 240 frames, a 1×1 `readPixels` per frame for sync (about 0.3 ms of each number is that round trip, so these are upper bounds). Script: `node wallpaper/bench.cjs`.

| Screen | Drop (side) | Reflections, full res | Reflections, half res (wallpaper) |
|---|---|---:|---:|
| 2560×1440 | 0.641 ms (950 px) | 0.542 ms | 0.382 ms |
| 3840×2160 | 0.910 ms (1426 px) | 0.669 ms | 0.404 ms |

Nearly flat growth from 1440p to 4K means the pass costs less than the sync. Not measured on the RTX 5070 or on a phone.

## Audio analyzer

First run 18.12.2026 on 60.40 s from three mono recordings decoded to float32 stereo at 48 kHz, AMD Ryzen 9 9950X3D, Windows x64, release with thin LTO. Time per 480-sample step from feeding the block to getting features and grid state; decoding, output, animation and GPU excluded; no thermal control.

| Run | Mean, µs | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| With tests, one thread | 27.77 | 26.00 | 34.60 | 75.30 | 116.00 |
| Alone 1 | 33.87 | 36.00 | 42.60 | 95.10 | 139.70 |
| Alone 2 | 33.12 | 26.10 | 41.80 | 94.10 | 140.00 |
| Alone 3 | 30.61 | 25.70 | 37.90 | 87.80 | 127.10 |

The 300 µs Windows target holds in this short run. A 10-minute warm run and a phone run are open. Analyzer state and vector payload: 114 864 bytes (stack, allocator overhead and host buffers not counted).

6040 steps gave 248 low hits, 232 other accents and 1 section change. These are counts, not accuracy: there is no independent labelling. Tempo confidence never reached 0.65 on these recordings, so motion uses local attacks only.

The synthetic 70 Hz kick every 500 ms with 45 ms decay exposed a conflict: the envelope spends exactly 180 ms under the gate, and the original full reset there wiped history before every kick. Now the published grid clears after 180 ms of silence and interval history lasts up to one second. The retest locked 500 ± 10 ms with confidence ≥ 0.65 on ≥ 90% of steps after spin-up.

```sh
cargo test --release --lib audio::tests
BULB_FFMPEG=<ffmpeg> BULB_DSP_FILES=<a>:<b>:<c> cargo test --release --lib benchmark_audio_files -- --ignored --nocapture --test-threads=1
```

The first runs ten synthetic tests (silence, DC, NaN, packed FFT power, anti-phase, band separation, low and high attacks, vibrato, texture change, 18 dB level shift, tempo, memory). The second decodes local files and never writes them into the repository.

## Response curve and motion

- 0.3.2, Too Much (HONEYMOAN) at player volume 20/25/30%: mean response 66.55 / 72.42 / 76.96 on the 1–100 scale. At zero: 1, with RGBA change of 0.0101 steps per frame.
- `tests/light.cjs` on 0.1.1: max mean RGBA change per frame 0.955% at default settings and 1.606% at intensity 150% with glow 200%; frames repeat only in the first 50 ms.
- `tests/rays.cjs` peak sharpness went from 25 (0.2.0) to 6 (0.2.1); 0.2.2 and 0.3.1 are at 6.5 and 8 against a limit of 8.
- `loopback::isolation` (`cargo test --release --manifest-path native/Cargo.toml loopback::isolation -- --ignored --nocapture`) plays a quiet 110 Hz tone for 650 ms: low band 0.862 for the own process, 0 for a silent parallel process. It does not test separation of streams inside one process.
