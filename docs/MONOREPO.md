# Monorepo and Bazel

Current runtime: `STATE.md`; reasons: `DECISIONS.md`.

## Horizontal layout

Solutions are reusable; projects compose them.

```text
solutions/                reusable solutions
  scheduler/              durable scheduler, SQLite queues, Connect/gRPC-Web
  ha-bridge/              HA executor adapter (binaries ha-bridge, ha-control, ha-scenario)
  ha-config-sync/         pull sync of the HA configuration
  mcp-gateway/            MCP Streamable HTTP: infra.read/fix/report, app chat
  currency-bot/           exchange rates, Telegram alerts, internal API
  voice-proxy/            speaker voice proxy to the assistants (Piper TTS)
  intercom/               WebRTC call signalling, phone to speaker
  phone-push/             phone delivery through FCM
  secrets-gateway/        owner-only app secrets API over OpenBao
  agent-host/             assistant shell over a CLI agent
  wakegrant/              one-time logon grants for the WoL machine
  windows-logon-provider/ Windows Credential Provider (Rust, Bazel)
  bulb/                   music visualisation: Rust core, C ABI, Android, web
  agent-hub/              remote access to own agent machines: contracts, relay, guard, connector
  code-index/             local code search over git projects (Rust CLI)
  heartbeat/              external dead-man switch (Cloudflare Worker)
  bb-home-dispatcher/     bb plugin: voice command executor
  bb-profiles/            bb plugin: isolated profiles

packages/                 shared code and contracts
projects/                 compositions and deployment
  station/                Pulsar, ADB, BLE, provisioning
  home-assistant/         HA, MA, STT, TTS
  home/                   Proxmox, K3s, Flux, backups, service composition
  mobile/android/         Kotlin/Views client (dev.proflyder.home)
platform/                 Bazel/toolchains, CI, deploy tools, quality
```

- A solution never imports a project and has no project-specific endpoint, DB
  path or secret; one solution runs in several projects.
- Alarms, reminders and timers are domain conveniences over durable scheduling
  and queues, not separate schedulers.
- `projects/station` and `projects/home-assistant` are independent;
  `projects/home` composes them.
- Code with two or more consumers goes to `packages/`, never copied.

## Languages

Rule: decision 35; services: decision 41.

| Layer | Language |
|---|---|
| platform services, `home-deploy`, health exporter | Rust on `packages/rust` |
| Pulsar, BLE gateway, station helpers | Rust (`rules_rust`, zig cross) |
| Windows logon provider | Rust (`windows-bindgen`, zig `x86_64-pc-windows-gnu`, decision 39) |
| `projects/mobile/android`, `platform/android/tools` | Kotlin (Views, Metro DI, single Activity) |
| `solutions/bulb` | Rust core and C ABI; Android glue in Kotlin plus C JNI (`rules_android_ndk`); JS web player |
| `solutions/heartbeat` | JavaScript ES modules (Cloudflare Workers, no npm) |
| bb plugins | JavaScript/TypeScript |
| CI glue (`platform/ci`, `platform/quality`) | JavaScript (`node --test`, no npm) |
| HA config | YAML |
| host glue | shell, Python stdlib |
| wake word ML, station dev tools, YAML checks, live e2e | Python |

There is no Go in the repository.

## Bazel

`MODULE.bazel` (Bzlmod) and the committed `MODULE.bazel.lock` are the root build
contract; `.bazelversion` pins Bazel; Android flags live in
`platform/android/android.bazelrc` (`--config=android`). One `/Cargo.toml`,
`/Cargo.lock`, `crate-universe.lock` and `rust-toolchain.toml` cover all
first-party Rust. Never add `WORKSPACE` or per-app toolchain settings. CI
routing for `MODULE.bazel`/`.bazelrc` changes: `TESTING.md`.

### Rust: one workspace

- `[workspace.dependencies]` holds exact pins and `[workspace.lints]` the shared
  lints; one `crate.from_cargo(name = "crates", ...)` gives `@crates//` to every
  target.
- Each crate passes `extract_cargo_lints(... workspace = "//:Cargo.toml")` to
  `lint_config`, so `cargo clippy` and `rust_clippy_test` lint the same thing.
- After adding a dependency: update `Cargo.toml`/`Cargo.lock`, run
  `CARGO_BAZEL_REPIN=1 bazel build ...`, then `bazel build` and `bazel test`.
- The Android platforms `//platform/android:arm64-v8a` and `:x86_64` are named
  after the ABI because rules_android uses the platform name as the
  `lib/<name>/` directory in the APK. Phone Rust targets
  (`aarch64-linux-android`, `x86_64-linux-android`) build as staticlibs that
  the NDK links into a JNI `.so` (`solutions/bulb/android`).
- Pulsar and the BLE gateway build for the station with the hermetic zig cc
  toolchain (`platform/bazel/zig`, `aarch64_linux`/`armhf_linux`). These
  targets are Linux-only and skipped on macOS.

## RPC contracts

Canonical schemas: `packages/proto/home/v1/*.proto`; the framed messages of
`packages/proto/hub` are described in `solutions/agent-hub/README.md`. One listener serves
Connect JSON/binary and gRPC-Web; there is no separate REST API. See `GRPC.md`.

## Boundaries

- HA/Pulsar: ringing, ringtone, TTS, volume, source restore.
- `solutions/scheduler`: durable schedules, timers, outbox, generic queue,
  leases/ack, server clock, scenario definitions.
- `solutions/ha-bridge`: executor adapter. `ha-bridge` leases `queue=home`,
  `ha-control` leases `queue=control` and owns the Home catalogue,
  `ha-scenario` leases `scenario`. It never owns schedules.
- bb plugins are not services: profile and allowlist live only in
  `bb-profiles`; the dispatcher's HTTP route is loopback and only an SSH forced
  command exposes it (decision 28).
- `projects/mobile/android` manages server state and does not own schedules.
- `projects/*`: composition, env, K3s manifests, systemd.

## Code notes

- `.bazelrc`: `clippy_flag=-Dwarnings` is required. The `[workspace.lints]`
  levels are `warn`, and without the flag a new clippy warning passes both
  locally and in PR CI.
- `MODULE.bazel`: rules_rust does not know `*-windows-gnu` (Bazel cannot tell
  it from msvc by `@platforms`), hence the patches. `x86_64-unknown-linux-musl`
  has the same constraints as the glibc host, so the musl toolchain for service
  images is selected explicitly.
- `.github/actions/nexus-cache`: the health check uses a path the public
  ingress serves (`/repository/npmjs/-/ping`), not `/service/rest`; when Nexus
  is down the rewrite stays off.
- `_android-release.yml`: release notes go through env, not interpolation into
  the script, so a PR title cannot inject shell.
