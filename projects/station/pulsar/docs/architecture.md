# Daemon architecture

Here: the structure of the code in `satellite/` that one file does not show: the workspace, the
normative execution model for all crates, floating point, sendspin-cpp linking, the `state.conf`
format for rolling back to `.prev`, ports. Not here: individual service and hardware behaviour (code
behaviour is in the code, reasons in the docs); the models and firmware libraries are in
[hardware.md](hardware.md), voice and arbitration in [voice.md](voice.md), Zigbee in
[zigbee.md](zigbee.md), the Bluetooth speaker in [bluetooth.md](bluetooth.md), and build, install and
releases in [development.md](development.md).

## Workspace

`satellite/` holds Pulsar's crates; the manifests, `Cargo.lock` (committed; build, clippy and tests
run with `--locked`) and `rust-toolchain.toml` are shared, at the monorepo root (`/Cargo.toml`,
`/rust-toolchain.toml`). Build, fmt/clippy/tests and cross-builds are Bazel (`BUILD.bazel` in
`satellite/` and `crates/*`; the toolchain, `@crates//` and C/C++ in the root `MODULE.bazel`).

| Crate | Responsibility |
|---|---|
| `pulsar` | the daemon: runtime and teardown (`main.rs`), the controller — all satellite logic, `state.conf`, the crash report |
| `pulsar-core` | shared parts: the `tracing` layers (the stderr contract and ESPHome sink), the actor supervisor, timers, volume, small shared types |
| `pulsar-model` | the model hardware description: `DeviceProfile` from capability structs (`Identity`, `Audio`, `VolumeCurve`, `Leds`, `Option<ClockPanel>`, `Input`, `Option<LightSensor>`, `Option<ZigbeeRadio>`, `Earcons`, `Option<Preroll>`) and detection from devicetree / `quasar.cfg` |
| `pulsar-alsa` | the firmware's libasound, loaded with dlopen; the PCM / ctl wrappers and narrow output types (no model) |
| `pulsar-esphome` | the ESPHome Native API server (plaintext / Noise) |
| `pulsar-mdns` | the mDNS responder: a pure DNS core and a UDP/rtnetlink adapter |
| `pulsar-arbiter` | wake-word arbitration between stations: the protocol, strategy and UDP actor |
| `pulsar-audio` | the microphone front-end (capture → Yandex VQE → spotters → 16 kHz stream) and the music features of the speaker reference signal |
| `pulsar-dsp` | pure DSP, no FFI or model: a typed ring, dBFS levels, the FFT spectrum, the endpoint detector, WAV |
| `pulsar-wake-events` | the wake-event recording contract v1: the sidecar/`stats.json` on serde, the writer thread and retention |
| `pulsar-media` | playback through the firmware's GStreamer (the Music / Announce channels) and the `Mixer`; a pure core, the GStreamer backend and the ANNOUNCE output are separated |
| `pulsar-playback` | the shared PCM output: the `PcmDevice` port (ALSA and fake), open/reopen with gates and backoff, xrun recovery, statistics and the ANNOUNCE-feed policy (`OutputTuning`) |
| `pulsar-sendspin` | the Sendspin player on sendspin-cpp through the C shim `shim/` (see ["C++ linking (sendspin-cpp)"](#c-linking-sendspin-cpp)) |
| `pulsar-ui` | the pure UI domain: LED effect rendering, clock animations and font, layer composition of both devices, domain types (`Effect`, `MusicStyle`, `ClockFace`), the shared `MusicSource` |
| `pulsar-hw` | the LED-ring / logo actor, sysfs/fb/i2c and the buttons; rendering is in `pulsar-ui` |
| `pulsar-clock` | the clock actor, sysfs output and the light sensor; layers and animations are in `pulsar-ui` |
| `pulsar-zbhci` | the Midi Zigbee radio transport: zbhci framing, the link and reset/boot (the tty is `home-linux`) |
| `pulsar-deconz` | the deCONZ protocol: SLIP, parameters and the server for ZHA / Zigbee2MQTT |
| `pulsar-zigbee` | the Midi Zigbee radio: roles, coordinator, router, flashing and service |
| `pulsar-bt` | incoming A2DP over the firmware's BlueZ and BlueALSA, a managed PCM output, AVRCP and taking over the stock player; [the Bluetooth contract](bluetooth.md) |
| `pulsar-update` | the backend of the "Firmware" update entity in HA |
| `pulsar-call` | calling the speaker as an intercom endpoint: the signaling client (Connect JSON), WebRTC on `str0m` (ICE/DTLS-SRTP), Opus, the jitter buffer; no model, HA or UI |

Primitives shared with other monorepo programs live in `packages/rust/`: `home-runtime`
(Supervisor), `home-actor` (Handle/channel), `home-telemetry` (`tracing` bootstrap), `home-linux`
(errno, sysfs writes, the tty and the Linux ABI: framebuffer, i2c-dev, evdev, local time). Pulsar's
crates only use them.

`third_party/` is only the sendspin-cpp build.

The diagnostic tools are a separate crate `crates/pulsar-probes/src/bin/<name>.rs`; `clap` parses
the arguments, `--help` is the help. The library crates contain no binaries.

| Tool | Purpose |
|---|---|
| `alsa_abi_probe` | the alsa-lib hw-params ABI on the `null` PCM, no audio |
| `api_selftest` | the API server with printing handlers for an external client |
| `lan_probe` | mDNS and arbitration checks on alternative ports next to the daemon |
| `ww_offline` | an offline run of the stock spotter over a capture recording |
| `frontend_probe` | the microphone front-end without the daemon: events, rates, raw capture recording |
| `player_probe` | player and `Mixer` scenarios at a capped volume |
| `sendspin_probe` | a Sendspin player without the daemon, for `tools/sendspin_server.py` |
| `hw_probe` | LED, clock, buttons, light sensor |
| `update_probe` | the HTTPS client and updater without the daemon |
| `zigbee_probe` | the Midi radio without the daemon: a coordinator with the deCONZ server, identification and firmware writing |

### Data flows

The daemon diagram; the number of microphones, the capture PCM and its rate depend on the model (the
"Audio" section of the model docs, index at [hardware.md, "Models"](hardware.md#models)).

```mermaid
flowchart LR
  mics[microphones + speaker reference<br/>ALSA capture per model] --> vqe[Yandex VQE<br/>libyandex_evil.so]
  vqe --> wake["Alisa" spotter]
  vqe --> cmd[command spotter]
  vqe -->|16 kHz| api[ESPHome API :6053]
  wake --> ctl[Controller]
  cmd --> ctl
  api <--> ha[Home Assistant]
  ctl --> player[firmware GStreamer]
  ss[Sendspin :8928] <--> ma[Music Assistant]
  ss --> alsa[ALSA dmix]
  player --> alsa
  ctl --> hw[ring, clock/sensor if present, buttons]
  zb[Telink Zigbee module<br/>/dev/ttyS2] <--> dz[deCONZ :6638]
  dz <--> zha[ZHA / Zigbee2MQTT]
  zb -.->|Router role| z2m[another Zigbee network<br/>Zigbee2MQTT / ZHA]
```

## Execution model

Normative for all crates; the code references the item numbers.

1. The process has one `current_thread` tokio runtime and a `LocalSet`. Every async task is spawned
   through `pulsar_core::supervisor().spawn_local(...)`, the shared `home_runtime::Supervisor` (one
   per thread) over a `TaskTracker` + `CancellationToken` that at the end stops the actors and
   returns the names of those that did not finish. `tokio::spawn` is not used
   (`tokio::task::spawn_blocking` is not forbidden by this rule; blocking loops are item 4). Servers
   off the station use the same `Supervisor::spawn` for `Send` tasks.
2. Every service is built the same way:
   - `pub fn spawn(cfg…) -> (XHandle, UnboundedReceiver<XEvent>)`; a service with no events returns
     only a handle.
   - Synchronous resource opening (bind, open, dlopen) is inside `spawn`. On error: if the controller
     keeps using the object, `spawn` logs the error and returns a degraded handle (commands are
     accepted, no output); if the controller can do without it, `spawn` returns an error of the
     service's own type.
   - `XHandle`: `Clone`, every method takes `&self`, is not `async` and never blocks. Commands go to
     a `tokio::sync::mpsc::UnboundedSender<Cmd>` and are handled by the actor in FIFO order. Getters
     read shared state the actor (or worker thread) updates before sending the matching event.
   - Every handle lives in the controller's `LocalSet` and may be `!Send`. Fields written only on the
     runtime thread (handle and actor) are `Rc<Cell>` / `Rc<RefCell>`; a borrow is not held across
     `.await` and does not enter FFI callbacks. Fields written by a `std::thread` are `Arc` + atomics;
     `Relaxed` is enough, the channel sets the order relative to the event.
   - A field written by the handle exists in one instance, in a shared cell: the actor reads and
     changes it in place, keeps no copy and does not publish it as a snapshot.
   - Right after a command a getter usually returns the former value: the actor or worker thread
     changes the state. If the getter is synchronous (the value is set by the handle method or
     `spawn`), its doc says so.
   - Events go through a `tokio::sync::mpsc::UnboundedReceiver<XEvent>`. The controller owns its state
     and selects events with `tokio::select!`; there are no re-entrant calls.
   - Whether the microphone streams and whether the music is ducked follow from the controller's state:
     `settle_audio()` computes both after every event and is the only caller of `set_streaming`. A
     handler changes the state (the dialog, the claim, the call) and never switches the stream itself.
   - The answer to a request that can be cancelled or preempted (playback, arbitration, a voice run)
     carries the id returned by the handle method (for example `PlayId`); the controller ignores
     stale ids. For an update check and install the id only ties the answer to the request.
3. Timers inside an actor are `pulsar_core::Timers<K>` (the key is the actor's enum). Keys that are
   due together fire in the order they were last armed; a repeating key counts its next period from
   the moment it fired. Keys of one snapshot fire in a row, with no other events between them, only
   if `timers.next()` is the first branch of a `tokio::select!` with `biased;`.
4. Blocking and realtime loops are separate named `std::thread`s (capture and VQE, the GLib main
   loop, the ANNOUNCE writer and its url reader, radio firmware writing; by the same rules, the sink
   callback on the sendspin-cpp thread). They send data out through an `UnboundedSender` and receive
   commands through atomics, a `Mutex` or `std::sync::mpsc`.
5. An actor ends when its command channel is closed (every handle dropped) and cleans up on exit. The
   shared primitive is `home_actor::Handle<C>`: `send(&self, C)` does not block, and the channel
   closes after the last handle. Threads stop in their owner's `Drop` (flag + join); the exceptions
   are in the docs by the code.
6. Do not hold a `RefCell` borrow across `.await`. Actor state is kept by value in its task.
7. Logs are written through `tracing::{debug,info,warn,error}!`. The backend is a `pulsar-core` layer
   over `home-telemetry`: it keeps the C++ stderr format `HH:MM:SS.mmm L file:line msg` (truncation
   at 1023 bytes, collapsing repeats every 30 s) and the ESPHome sink `[W][file.rs:12]: msg`;
   third-party crate records via `log` arrive over the `tracing-log` bridge. A tool whose crate
   binary is not named `pulsar*` calls `pulsar_core::add_own_target(module_path!())` (near
   `init_logger()`, order does not matter), or its records count as foreign.
8. `unsafe` and every `libc` call (including `std::env::set_var`) live only in the `sys.rs` / `ffi.rs`
   modules (in `pulsar-media` `gst.rs` is the FFI module), `pulsar-core/src/compat.rs`,
   `packages/rust/home-linux` (sysfs `pwrite`) and the crash handler.
   - Every crate has `#![deny(unsafe_op_in_unsafe_fn)]`, and every `unsafe` block a `// SAFETY:`
     comment.
   - dlopen symbols are resolved once into a struct of function pointers.
   - C struct layouts are `#[repr(C)]` with a compile-time `assert!(core::mem::offset_of!(…) == …)`
     under `#[cfg(target_arch)]`.
9. Code comments are [AGENTS.md, "Code rules"](../AGENTS.md#code-rules).
10. `bazel test //projects/station/pulsar/satellite/...` must pass (fmt, clippy, tests).

## Floating point (FMA)

- Rust never fuses a multiply with an add on its own. Where a bit-for-bit match with the station
  build matters (thresholds, rounding to an integer, hysteresis, a bit decision), `a + b*c` is
  written as `mul_add` — one rounding instead of two; the result may differ from the separate
  operations by 1-2 ulp. Such a site has a reason in the docs. Do not add or remove the fusing.
- The `mul_add` placement is pinned by golden tests: `pulsar-dsp` `tests/spectrum_golden.rs`,
  `pulsar-ui` `led_fx/tests.rs` and `clock_fx.rs`, `pulsar-media` `tests/mixer_golden.rs`,
  `pulsar-core` `ambient.rs`. Without a test but by the same rule: the wake level
  (`pulsar-dsp/src/level.rs`, `mean_square`), the `ww_offline` energies, the case-color matrix
  (`pulsar-ui/src/leds.rs`), the clock music ranges (`pulsar-ui/src/clock.rs`), the clock volume
  number (`controller/media.rs`).
- The armhf build gives a hardware `vfma` for `mul_add` only with `-C target-cpu=cortex-a53` (set by
  the toolchain in `MODULE.bazel`, see ["C++ linking (sendspin-cpp)"](#c-linking-sendspin-cpp)).
  Without the flag (for example a manual `cargo build --target armv7-unknown-linux-gnueabihf`)
  `mul_add` becomes a libm `fmaf` / `fma` call: the same result, but noticeably slower per sample in
  hot loops. On the x86_64 host `mul_add` is also a libm call.
- `sinf` / `cosf` / `log10f` come from zig's compiler_rt in the armhf build and from glibc on
  aarch64; they sometimes differ by 1 ulp, so the spectrum is compared with a tolerance.

## C++ linking (sendspin-cpp)

The `pulsar-sendspin/shim/` shim and the static sendspin-cpp libraries are the only C++ in the build.
Bazel builds them: a `cc_library` from `http_archive` repositories
(`satellite/third_party/bazel/`) through the hermetic zig 0.14.1 cc-toolchain (`platform/bazel/zig/`;
`-C target-cpu=cortex-a53` for armhf is set by the toolchain flags in `MODULE.bazel`). The shim is a
`cc_library` in [`pulsar-sendspin/BUILD.bazel`](../satellite/crates/pulsar-sendspin/BUILD.bazel); it
enters `link_deps` only for the `:station` platform; the host build (`bazel test`) stays without C++
and without the `sendspin_ffi` cfg.

- `c++abi` and `-Wl,--start-group` / `--end-group` are not needed: zig links its libc++, libc++abi
  and libunwind statically. Bazel keeps the static-archive order.
- `NEEDED`: aarch64 — only `libm.so.6` and `libc.so.6` (the maximum symbol version is `GLIBC_2.34`);
  armhf — `libm.so.6`, `libpthread.so.0`, `libc.so.6`, `libdl.so.2`, `ld-linux-armhf.so.3` (the
  actual maximum is `GLIBC_2.18`), `hard-float ABI`.
- `build.rs` in `pulsar-sendspin` stays only for the host build: it does not compile C++ or set
  `sendspin_ffi`. For the stations Bazel sets the cfg and linking.

## state.conf and rolling back to .prev

`state.conf` is `key=value` per line. `supervise.sh` can roll the station back to `.prev` (an older
build, including the C++ daemon), and both binaries read one file, so the format is byte-compatible
with the C++ daemon:

- Existing keys do not change the format: numbers are written as `%g` (6 significant digits) and read
  as `strtof`, in the C locale regardless of any `setlocale` in the process; booleans are `0` / `1`;
  `zigbee_flash_failed` is lowercase hex without `0x`.
- New keys are added with safe defaults.
- Volume: `volume2=` is the volume on the stock curve, the main value; `volume=` is the same raw
  level on the former builds' curve, for the `.prev` binary. On software-volume models (Mini) `volume=`
  holds the normalized 0..1 volume itself, not a raw level.

Writing (`Settings::save`, `Store`): the whole file is written to `<path>.tmp`, then fsync, a rename
over `state.conf` and a directory fsync. On the Lite 2 `/data` is ubifs, where a rename reaches the
flash before unsynced data, and without fsync a power loss could leave an empty file. A failed write
is logged, the temporary file is removed, the old `state.conf` stays, and the change counts as
unsaved until the next change or flush.

- `Store::load` treats only a missing file as a first start. On another read error the defaults apply,
  the error is logged, and the first save renames the old file to `state.conf.unread`.
- `Controller::persist()` defers the write: the file is written 1 s (`SAVE_DELAY_MS`) after the last
  change, so a slider or a held volume key gives one write. The `Store::due()` branch is in the
  controller's `select!` right after the timers.
- `Controller::persist_now()` writes at once, cancels the deferred write and returns whether the file
  reached disk. This is how `update_attempt` (an install begins; the former value returns after a
  non-fatal install error, so a release that was rolled back stays marked), `zigbee_role` together
  with resetting `zigbee_flash_failed` (before a restart), `zigbee_flash_failed` after a rejected
  radio image, and the switches `mic_muted`, `bluetooth_enabled`, `wake_event_recording` and
  `wake_dry_run` are written. If the
  `update_attempt` marker could not be written, the install does not begin: the former value is
  returned in memory, HA sees it as failed, and a warning goes to the log.
- Start-up fixes (volume migration, an unknown case color), a new version resetting `update_attempt`
  once it is stable, and putting the former `update_attempt` back on an exit mid-install go through `persist()`.
- After `run()`, `main` calls `flush_settings()` once, already under watchdog teardown: a hung fsync
  does not block the exit, and an aborted write leaves the old file. A crash or SIGKILL loses the last
  second's changes.
- A new key that must survive a restart, crash or binary swap right after a change is written through
  `persist_now()`.

### `pulsar-alsa`

- `init(lib_path)` is called in `main` before the runtime, threads and libraries start (`pulsar-alsa`
  must not load before that): the caller first does `Playback::apply_env` (sets `ALSA_CONFIG_PATH`;
  Mini only — `/data/pulsar/asound.conf`, and only if the file exists; otherwise an error in the log),
  then passes `Playback::alsa_lib`; on the Mini this is the absolute
  `/system/vendor/quasar/libs/libasound.so.2`, because the firmware directory is outside the loader's
  search path. The crate does not know `pulsar_model`: the amplifier gates arrive as
  `OutputGates`, the PCM as `PlaybackSpec`. With such a path `init` loads the library at once
  (RTLD_GLOBAL), before GStreamer: the `NEEDED libasound.so.2` of `libquasar_gstreamer.so` then
  resolves to this copy by SONAME, whether it has a RUNPATH or not (not verified on the Mini). The
  other models load libasound lazily by SONAME. `supervise.sh` and the station scripts do not set the
  environment for the Mini.
- For `hw_params`, `set_rate_near` / `set_period_size_near` / `set_buffer_size_near` /
  `get_period_size` / `get_buffer_size` first look for `__snd_pcm_hw_params_*`, then the plain name:
  in the versioned alsa-lib (Midi images with armhf userland) the plain name may bind to the ALSA_0.9
  compat entry, which takes values instead of pointers (period/buffer read as 0, the activation
  phrase fails).
- `load()` is idempotent; the first failure logs an error once with the dlerror text, then `open`
  returns `AlsaError { op: HwStep::Load, code: -ENOENT }`. Every call's errors are `AlsaError` with a
  step and errno; `Display` prints the step and `strerror`.
- `quiet_error_handler()` writes alsa-lib noise to `log::debug` only at the Debug stderr level.

### `pulsar-esphome`

- mDNS is split out of ApiServer: the controller creates the responder, and ApiServer only gives
  `mdns_txt()` and the `MdnsTxtChanged` event. The "IP address" sensor's IP comes from
  `pulsar_core::net::best_interface()`.

### `pulsar-mdns`

- The pure `dns` core builds packets from typed records and answers questions; `actor` is UDP,
  rtnetlink and the announcement series. There is no own thread: the actor lives in the shared
  `LocalSet`.
- If 5353 is taken without `SO_REUSEADDR`/`SO_REUSEPORT`, the responder takes an ephemeral port and
  only announces. `add_service`/`set_txt` right after `spawn` (before the actor's first run) go into
  the start announcement.
- The `lan_probe mdns` diagnostics are `tracing` events with the target `pulsar_mdns::answered`;
  there is no separate channel in the public API.

### `pulsar-arbiter`

- The wire format (`wire`) and the decision (`strategy`) are pure functions; `actor` owns the
  broadcast socket and timers. The format is shared with the `.prev` C++ binaries and does not change.
- Socket did not open → warn, `ok() = false`, `claim(decide = true)` gives
  `Decided { won: true, peers: 0 }` at once (the `Solo` strategy). `decide = false` is broadcast only
  (a busy-claim on a timer ring). An already-sent `Decided` may arrive after `cancel()`: the
  controller forgets its `ClaimId` on cancel and matches events by id.
- The `lan_probe` diagnostics are a `tracing` event with the target `pulsar_arbiter::claim`.

### `pulsar-audio`

- A dlopen / VQE / spotter error is logged, the handle is degraded (no events). A PCM that did not
  open is not a start error: the capture thread logs the error and retries the open every 2 s. The
  threads stop in the `Drop` of the last handle clone.
- `ricardo/` is the C++ bridge to the same microWakeWord as the C++ build: the vendored microfrontend,
  `libtflite.so` with the Yandex FULL resolver, the model
  `/data/pulsar/wakewords/ru_ricardo_mww.tflite`. The Rust side (`src/ricardo.rs`) owns only an opaque
  handle; `frontend` feeds the detector the same cleaned chunk as the native spotter and takes the
  pre-roll from the shared ring (for the id `ricardo`, `Fixed(8)`, 256 ms: the minimal front cut on
  which three real commands recognized exactly in the 2026-10-30 sweep on v27/Midi, n=3; empirical,
  not a guarantee for other commands). Without the model or `libtflite.so` the detector logs an error
  and gives no wake events; the rest of the front-end does not crash.
- `stats()` / `frame()` / `set_raw_tap()` are only for `frontend_probe`: thread counters, the audio
  chunk size and raw capture for `--record`. The capture format is set by
  `pulsar_model::CaptureFormat` (`S16`, or `S32 { shift }` — S32_LE with right-justified 24 bits, Mini:
  `shift=8`); before VQE a sample is converted to i16 with the shift and saturation. The FIFO and
  pre-roll rings are one `pulsar_dsp::Ring`; the level and FFT spectrum, the endpoint detector and the
  WAV header live in `pulsar-dsp`, event recording and contract v1 in `pulsar-wake-events`.
- The wake-word level for arbitration and the music-visualization FFT are computed in blocks of 512
  samples (32 ms at 16 kHz) regardless of the VQE chunk: `LevelHistory` and `SpectrumAnalyzer`
  accumulate the Mini 3 and Mini 16 ms chunks into a full block, so the level window (47 x 32 ms) and
  the music frame rate are the same on all models.
- The wake-word pre-roll (the "Command right after wake word" switch, `wake_preroll=` in `state.conf`,
  on by default; `FrontendHandle::set_preroll`, which off gives an empty `preroll`, the stream hold
  stays): the spotter confirms the word a few chunks after it ended. The library also describes a
  two-stage path (event 3 `1ST_STAGE_HIT`, the verifier waits for data, 5 is the confirmation, 6 the
  rejection), which the `FirstStage` rule rests on. No model uses it now: both Lite 2 models and
  "Yandex" on the Midi do not emit event 3 (only 2), while "Alisa" on the Midi has event 3 in the same
  chunk as the confirmation 5 and counts nothing; all use `Fixed`. The processing thread holds a ring
  of the last 1.024 s of the stream HA gets, `VQE_OMNI` times the microphone gain (32 chunks of 32 ms, 64 of 16 ms on the Mini 3 and Mini)
  and puts into `FrontendEvent::Wake { preroll }` the audio from the word's end to the confirming
  chunk inclusive. The length is the rule from `Preroll` for the model id (the directory name, `alisa`
  / `yandex`) or for `ricardo` when the custom detector is active (its native directory stays `alisa`
  as a fallback path): the chunks after the 1st stage plus an offset or a fixed number; an id without a
  rule gets an empty pre-roll (the Mini has no rules). The values are taken with an undershoot so the
  word itself does not reach STT (HA does not remove it from the text): on Lite 2 the shortest
  measurement over loud words, on the Midi all words are at the noise floor and the measurement does
  not separate an artifact from a short delay, so a typical value is taken; finally all values were set
  by acceptance through HA. The Mini 3 was not measured: its values are the Lite 2 lengths in time.
  Every trigger writes `wake timing: first_stage=<chunks> speech_end=<chunks> preroll=<chunks>`
  (`speech_end` is how many chunks ago the `VQE_OMNI` level was no lower than −20 dB from the window
  peak). If the names of events 3 / 6 in the library are wrong (`spotter event table differs` in the
  log), the anchor is off and the rule's fallback value applies.
- After `Wake` the processing thread sends `Audio` until the owner calls `wake_handled()` (a counter,
  `set_streaming` does not touch it): the chunks between the confirmation and the controller's
  `set_streaming(true)` continue the pre-roll without a gap. The controller calls `wake_handled()`
  exactly once per `Wake`, after `on_wake`; the pre-roll goes into the request, or waits for the
  arbitration result.
- Wake-event recording (`pulsar-wake-events`, contract v1, RICARDO.md "Wake-event recording"): the
  processing thread additionally holds a 31-second ring of the detector's input `VQE_OMNI_WITH_GAIN` (~1 MB) and
  accumulates windows of confirmed triggers (`hit`, 3 s before + 1 s after), local maxima of the
  windowed mean in the 0.5..cutoff band (`near`) and presses of "Wake: not heard" (`miss`, the last
  30 s). Finished buffers go to the `wake-events` thread through a bounded channel (`try_send`;
  overflow is counted in `dropped`), and file I/O and retention are only on it. The detector's
  threshold and window are read from the model manifest `<stem>.json`
  (`micro.probability_cutoff`, `micro.sliding_window_size`), otherwise 0.9 / 10, and passed to C++ via
  `mww_configure`; `mww_feed` returns the windowed mean of every chunk, not only on a trigger. The
  `wake_dry_run` mode records a hit with `outcome=dry_run` and starts no dialog, takes no part in
  arbitration and does not duck music. The controller fills the sidecar's `outcome`/`stt_text` when the
  dialog this hit started ends (the id arrives in `FrontendEvent::Wake { event_id }`; `arbiter_lost` is
  a lost arbitration, `cancelled` a repeat wake/local cancel/mute, `error` a pipeline error,
  `empty_stt` an empty STT), and marks `false` on the false-trigger button. `stats.json` is written no
  more than once every 60 s and on thread stop.

### `pulsar-media`

- `PlayerEvent::Done` arrives exactly once per `play()`. A list that finished on the GLib thread before
  `stop()`/`play()` gets the actual `ok`; a list displaced by `stop()`/`play()` gets `false`
  synchronously from that call.
- A dlopen / `gst_init` error is logged ("player init failed"); the handle is degraded: every `play()`
  → `Done { ok: false }`, `state()` = Idle. There is one player per process: a repeat `spawn()` logs an
  error and returns a degraded handle. At start the player sets `pulsar_alsa::quiet_error_handler()`.
- ANNOUNCE does not play through alsasink: playbin decodes to `fdsink` on a socketpair (S16LE 48 kHz
  stereo), a reader thread per url queues the PCM (up to 1 s, then the decoder waits), and one writer
  thread (`pulsar-playback/src/announce.rs`) writes it to `Playback::pcm`. The writer starts when 200 ms have accumulated
  (or a url end arrived); ANNOUNCE buffering messages do not pause it. If the queue is empty and the
  device has less than two periods, the writer tops up with silence and waits 200 ms again: the device
  does not run dry (a dmix restarted after running dry lost ~60 ms of the next samples on the Midi). A
  stalled thread gives silence for the stall, nothing is dropped. A pipeline EOS does not end the url:
  after the last sample 100 ms of silence is written, and the next url and `Done` go when `snd_pcm_delay`
  reached 0 (on the Midi the delay is under-reported by ~70 ms, and waiting to the last sample's delay
  cut the end), then the PCM closes. PLAYING ANNOUNCE means "the first samples went to the device". The
  ANNOUNCE channel gain (ducking, mute) is applied by the writer to what it writes to the device:
  playbin volume would act on PCM already in the queue (up to ~2 s). `pause`/`resume` on ANNOUNCE do
  nothing. Why: alsasink in GStreamer 1.14 does `snd_pcm_drop` on pause (~200 ms of speech was lost on
  every buffering pause, which lasted ~1.8 s), and with `sync=true` late samples are dropped; the
  appsink API is not exported in the Midi library. The `fdsink` fd changes only in NULL.
- The crate is split into the pure core (`core.rs`: the playlist, retries, `PlayState`, `Ramp`,
  `PlayId`/`Done`), the GStreamer backend (`backend.rs` + `gst.rs`) and the ANNOUNCE output
  (`pulsar-playback`). GStreamer is initialized once per process (`OnceLock`), an error is
  `PlayerInitError`; a second player in the process gets `AlreadyStarted`. `Mixer::open` returns
  `Result<Mixer, MixerError>`, and on error the controller takes `Mixer::fallback`.
- `Mixer::open` takes raw only if the read succeeded and raw > 0, otherwise volume 0.5 (0.1 on a model
  with `software_volume`); without a control, on a model with `software_volume` (Mini) the volume is
  held in memory, `available() = true`, and the controller applies it to the player and Sendspin
  channels. On other models without a control `available() = false`. `set_volume`/`set_muted` write the
  control and fields at once, and getters read the fields. Software volume uses the same 60-dB curve as
  the other models' softvol (`pulsar_core::volume::master_gain`: a 5% step = 2.55 dB). The Mini curve
  is the same stock `STOCK_VOLUME` map with `volume_min_step=true`; `mixer.rs` takes the curve from
  `pulsar_core::volume`.
- On the Mini the amplifier gates are enabled around each PCM open: the Sendspin sink and ANNOUNCE
  writer open the device through the shared `pulsar_alsa::open_playback(model)`, which writes 1 to
  `amp_table` before and after the open (dmix turns it off when the last client closes, the open
  itself may reset it, and the driver zeros it on PCM close). `aux_amp` and `SPK mute` are not
  touched ([mini.md](mini.md));
  the MUSIC pipeline, whose alsasink opens the device inside GStreamer, instead calls
  `pulsar_alsa::enable_output(model)` before the pipeline starts and again when it reports PLAYING (by
  then alsasink has opened the device). Idle stays gated, so enabling is before every start. The sink
  is `mini` from `/data/pulsar/asound.conf` (dmix).

### `pulsar-motion`

- Music features for the app's Bulb visualization. The Sendspin sink gives a copy of the PCM before
  software volume (`MotionTap::feed`), and the `pulsar-motion` thread runs it through
  `bulb::audio::Analyzer` (10 ms step, 10 features: low, body, air, energy, tone, brightness, flux,
  impact, accent, section).
- The analysis runs only while at least one listener is connected (the `listening` flag): without the
  app the PCM is not copied and no CPU is spent. Under the sink mutex there are no allocations: the PCM
  is copied into one of 16 pre-allocated 12 KB buffers (the pool is created at the first listener and
  returned by the analysis thread); an empty pool or a full queue drops and counts the chunk (the sink
  never waits). The packets are fixed-size `wire::Datagram`s (5 feature and band steps, ~400 bytes) in
  bounded channels, no heap; the client thread assembles the needed version's bytes into its reusable
  buffer.
- Audio sync: the sink passes `feed` the delay before the chunk's first frame plays (`snd_pcm_delay`
  minus the chunk length), each 10 ms frame gets its own deadline, and the analysis thread sends a
  packet no earlier than the deadline (up to 128 waiting packets). The app's picture lags only by the
  network and the jitter buffer.
- The `pulsar-motion` thread lowers itself to nice 10 (`setpriority` for its tid) and does not compete
  with the wake word and audio.
- `GET /v1/motion` on port 8929: an HTTP header, then binary packets until the connection breaks. A
  packet: `BM`, version 1, a kind (0 frames, 1 stop, 2 idle), epoch u16 LE, the first frame's seq u32
  LE, the frame count u8, then 10 bytes per frame (0..255). The impact/accent/section events are not
  zeroed by quantization. Frames go in fives (20 packets/s, 61 bytes, ~1.2 KB/s), and in silence an
  idle packet once a second. A new stream, a break or a new listener changes the epoch.
- Spectrum: `GET /v1/motion?bands=N` (any N > 0) enables version 2 for that client only. The version 2
  header is the same 11 bytes with version 2 plus a spectrum-width byte (currently 64), then per frame
  10 feature bytes and 64 band bytes. The bands are `Analyzer::spectrum`: the power peak of the long
  FFT's bins (2048, already computed for the features) in 64 logarithmic bands 30 Hz-16 kHz
  (`bulb::audio::band_edges`, the same edges as Bulb's local capture), amplitude in dB from −60 to 0 →
  0..255 (`band_level`). While the analysis is closed by silence, the bands are zero. A client without
  `bands` gets the former version 1 byte for byte, so old apps and the relay work as before; old
  firmware ignores the query and gives version 1, and new clients accept both. The version 2 stream: 20
  packets/s of 382 bytes, ~7.6 KB/s.
- Access, shared with the metrics port: the address list from `motion_allow=` in `state.conf` (the HA entity `motion_allow`, set by
  the deploy from OpenBao — the K3s node address where `ha-control` runs); `PULSAR_MOTION_ALLOW`
  overrides the file. An empty list means loopback only. A change from HA applies to new connections
  without a restart (`SharedAccess`). Other connections are closed right after `accept`, before reading
  the header. At most 8 concurrent connections (before reading the header), 3 s for the whole header,
  TCP keepalive 10 s + 3x3 s, a 3 s write timeout.
- Up to 4 listeners; the real consumer is one — `ha-control` (`/v1/player/motion`). The relay breaks
  the stream after 4 s with no bytes (the station sends idle once a second), and the app does the same
  and reconnects.
- Cost: `motion_bench` is 27 µs per step on an Apple M (0.27% of a core); the estimate for the
  station's Cortex-A53 is x10-15: 0.3-0.4 ms per step, 3-4% of one core, only while the Music screen is
  open. The spectrum bands add 0.45 µs per step on an Apple M (+1.8% to the analysis, within
  `motion_bench` noise), and on the A53 ≈5-7 µs, that is ≈0.05-0.07% of a core: the FFT is not
  repeated, only a pass over ~680 bins and 64 logarithms. To measure on the station without a separate
  binary: `/data/pulsar/pulsar --motion-bench [seconds]` prints the time per step and the core share at
  the same nice.

### `pulsar-sendspin`

- Without sendspin-cpp (host build, the `sendspin_ffi` cfg unset) `spawn` returns
  `Err(SendspinInitError::Unsupported)`.
- One state: the actor, `StreamHold` and the visualizer read `Status` (one atomic pair); only
  `StreamHold` writes `streaming`. Every main-loop callback goes through `EventHandler`: the sink
  configuration, the log, the event and the stream edge are in one place.
- Identity/pairing is behind the `IdentityStore` trait: `FileStore` repeats the C++ daemon's format
  (the blob file names and `unpaired_access` byte for byte), `MemoryStore` is for tests.
- A stream end without `stopped` in the group state is held for 1 s (the sink is released at once): a
  stream restart by the server (seek / skip) does not jolt the HA media-player state and the music
  displays. `stopped` ends a held end at once.
- `yield_to_local()` only sends `client/leave`, and does not change `streaming` synchronously.
- Secrets do not reach the log: the library's `fprintf` on the station is built as
  `-Dfprintf=pulsar_filtered_fprintf` and passes through the Rust redactor `secrets::redact` (the PSK
  value and `SP:` tokens are masked). The token is never logged; pairing is by a six-digit code on the
  clock / in the log.
- A restart exit (`enabled` exists: `ctl.sh restart|reload`, HA Restart, an update) sends
  `client/goodbye` with reason `restart` before stopping the client: by protocol only `restart` lets
  the server (Music Assistant) reconnect. The library's `stop()` otherwise sends `shutdown`, after
  which MA deliberately does not dial this URL until its provider restarts. `ctl.sh disable` removes
  `enabled` first, so `shutdown` stays there.

### `pulsar-hw` and `pulsar-clock`

- A framebuffer / sysfs open error is logged ("LEDs unavailable", "clock unavailable"), the output
  becomes a no-op, and the state works. `set_case_color` only sends a command, and the actor reads the
  matrix from `/system/vendor/quasar/ledconfigs/<stem>.json`; the correction works without open LEDs
  too.
- `spawn_input` returns `Err` if no device opened.
- `spawn_light_sensor` returns the first value at once.

### `pulsar-zigbee`

- `join()`: the actor checks the Running phase and the router role, then `ready && !joined && !joining`,
  sets `joining`, clears the error, sends steering, arms a 90 s timer and sends `Changed`. `leave()`:
  under the same conditions (Running, router, ready) it clears `joining` and the error, without
  `Changed`.
- The frames both firmwares exchange with the host are in [zigbee.md](zigbee.md#router).

### `pulsar-update`

The domain (`version`, `release`, `error`) does no I/O: `Version` is the `vX.Y.Z` tag with a
`describe` suffix and the current-semantics comparison; `Release`/`Layer` are typed, and the layer
digest is a `Digest` type, not a string; `UpdateError` carries a `fatal` flag (a fatal release or an
error worth a retry). Ports: `ReleaseSource` (OCI/GHCR on reqwest, an anonymous pull token and the
`latest` manifest) and `Installer` (the filesystem, the `<staged> --version` probe). `pulsar-update`
assembles them into an actor on a `home_actor::Handle`; the job is a separate supervisor task with a
`CancellationToken`, so the daemon's exit cancels the download and probe.

- `check()`/`install()`: `None` = busy, the request is not accepted, no event; `Some(id)` is a
  `RequestId` from a shared counter from 1. `busy` is set synchronously in the handle before sending
  the command; the job clears it right before sending `Checked`/`Installed`. The window when `busy()`
  is already false but the event is still queued: for `Installed` the controller's install flag closes
  it; for `Checked` the controller, which does not start an install until the check id is handled.
- When every handle is closed (the daemon exits), an install in progress is cancelled: before
  `--version` and the binary swap it aborts (`pulsar.new` is removed), an already-running swap
  finishes; no final event is sent.
- GitHub Releases are not used: the only source is the OCI package in GHCR
  ([development.md, "Updates from HA"](development.md#updates-from-ha)).

The meaning of individual keys: `zigbee_role` / `zigbee_flash_failed` —
[zigbee.md, "Roles and state.conf"](zigbee.md#roles-and-stateconf); `update_attempt` —
[development.md, "Updates from HA"](development.md#updates-from-ha).

## Ports and test mode

- Base ports: ESPHome API 6053, Sendspin 8928, the music feature stream 8929 (`pulsar-motion`),
  metrics 9101, deCONZ 6638, wake-word arbitration 6054 (UDP broadcast; the protocol is
  [voice.md, "Arbitration between stations"](voice.md#arbitration-between-stations)).
- `PULSAR_PORT_OFFSET=<u16>` (default 0) is added to each of them. A test instance
  (`tools/station.sh test-start`; only with the supervisor stopped, see [stations.md](stations.md))
  runs on offset ports: HA, Music Assistant and Z2M/ZHA do not connect to it, and it takes no part in
  live stations' arbitration on 6054.
- With a non-zero offset mDNS does not start: HA and Music Assistant do not see the test instance.
- The controller sets the ports and passes them to the services in the config; the daemon does not use
  the config defaults (`ApiConfig::default`).
