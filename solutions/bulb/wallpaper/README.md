# Bulb for Wallpaper Engine

Web wallpaper: the Bulb drop in the centre, the current track and artist, a wave from the Windows output spectrum with a progress bar, background reflections, and on the edges a clock with weather and the home infrastructure HUD. Motion, palette, AGC, beats and gaps run in the shared core, the same code as the Android app ([DESIGN](../DESIGN.md#one-behaviour-on-every-surface)). The native [`bulb-engine`](../engine/README.md) replaces this wallpaper; this build stays for machines that still run Wallpaper Engine.

## Build and install

```bash
cd solutions/bulb
node wallpaper/build.cjs
```

Needs Node from `mise.toml` and the `wasm32-unknown-unknown` target. The script builds the Wasm without debug info, takes GLSL from `android/src/main/assets/bulb/`, inlines `web/engine.js`, `wallpaper/hud.js` and `wallpaper/wallpaper.js` into `index.html`, and writes `dist/wallpaper/`: `index.html` (no external dependencies; CSP allows only `connect-src https:`), `project.json`, `preview.jpg` and `Bulb-Wallpaper.zip`. Zip entries have fixed dates and order, so the same toolchain gives the same SHA-256. `--wasm <path>` uses a ready Wasm, `--out <dir>` changes the output.

Install: unpack the zip on Windows, then Wallpaper Engine → Open wallpaper → Open from file → `Bulb/index.html`. For track title and artwork turn on Media integration in Wallpaper Engine's general settings. Audio comes from the default output device whatever the player.

HUD and weather need a server address and an app token with only the `system` module (Home app, Access screen, or `POST /v1/access/tokens {"name":"wallpaper","modules":["system"]}`; the token is shown once). Set the wallpaper properties: server address `https://control.<home domain>` without a path, the token, and a city or `lat, lon` (empty uses the server's external IP). The PC must be on the LAN or VPN. Without address and token the HUD shows a hint; the clock always works.

Property labels in `project.json` are Russian on purpose: they are the UI the owner sees in Wallpaper Engine. Keys: `blackbackground`, `reflections` (on), `diagnostics`, `progressleadms` (0–3000 ms), `clock`, `clockcorner`, `weather`, `weatherplace`, `hud`, `hudcorner` (top right), `hudscale` (50–200%), `hudopacity` (20–100%, default 85), `serverurl` (`https://` only), `token`.

Without WebGL 2 the wallpaper shows only text and the wave; the reason is visible in diagnostics. The old 2D fallback was removed because it drew a different drop with its own formulas.

## HUD, clock and weather

One request every 20 s: `GET /v1/system/hud` on mcp-gateway, which already reads Prometheus, Alertmanager and Flux metrics for the app's System tab and already has ingress and token checks on `/v1/system/`. ha-control was not used: it is about HA control and does not talk to Prometheus. Response format: [mcp-gateway README](../../mcp-gateway/README.md). Weather is in the same response. `navigator.geolocation` is unreliable in Wallpaper Engine and is not used.

| State | Look |
|---|---|
| all fine | green dot, `NOMINAL`, muted section tags, PVE and K3s VM resources, versions line |
| warning | amber dot pulses, only problem lines under the tags |
| critical | red dot and tags pulse, problem lines red |
| no link | panel dims and desaturates, `LINK LOST`, last sync time, no error UI |
| not configured | `NO DATA` and a hint to set address and token |

A change of overall status plays one scan-line glitch (0.7 s); otherwise the panel is static. Accent colour follows the Bulb palette at most once per 2 s. Resources: one block per host (PVE and running VMs with `k3s` in the name, at most three) with CPU %, MEM and DSK as `used/totalG` in GiB. An old gateway without bytes shows percent. No line may overflow the panel: text ends in an ellipsis (`text-overflow: ellipsis`, `min-width: 0` on flex and grid cells). Lines without data are not drawn.

The clock is 24-hour with the `ru-RU` locale, updated on the minute; weekday and date strings are Russian on purpose. Weather: drawn SVG icon, temperature, feels-like, place, a 6-hour trend labelled with hours, and three days starting today.

Cost: DOM and CSS only; data changes every 20 s, the clock every minute, the only constant animation is the problem pulse. On `setPaused` polling and the clock stop and CSS animations freeze; data refreshes at once after resume.

## Checks

- `node tests/conformance.cjs`: the wallpaper Wasm on the shared fixtures against golden.
- `ARTWORK=<png> node wallpaper/preview.cjs`: headless Chrome screenshots with a mocked WE API into `dist/wallpaper/preview/`.
- `HUD_ONLY=1 node wallpaper/preview.cjs`: HUD, clock and weather only, 2560×1440, from `engine/core/testdata/hud-healthy.json`, `hud-alerts.json` and a network failure; time is fixed.
- `SIZE=1440,1440 TILE=1 node wallpaper/preview.cjs`: redraw `wallpaper/preview.jpg`. The file is in Git so the build does not need Chrome.
- `node wallpaper/bench.cjs`: drop and reflection timing at 1440p and 4K ([RESULTS](../RESULTS.md#background-reflections)).

## Code notes

- `hud.js` is bundled before `wallpaper.js` and exposes `window.bulbHud` (`apply`, `setPaused`, `palette`).
- Clock and HUD cannot share a corner: on a clash the clock moves to the mirrored corner.
- The glitch moves the block with `translate`, not `transform`, so it keeps the `hudscale` scale.
- A request older than the last change of address, token or place is dropped by a generation counter.
- Wallpaper Engine gives only a spectrum (64 bands per channel at about 30 fps), so a true waveform is impossible here. v1 mapped those bands to features with fixed thresholds and the drop barely moved: the WE band scale is far below the station analyzer's. That is why AGC and the floating-floor beat exist (decision 38).

## Open

- A flowing wave instead of per-band bars.
- Track text changes instantly on a new song; palette and ambient already fade.
- GPU, CPU and memory measurements on the RTX 5070 PC.
