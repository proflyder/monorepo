# Development

A reference for build, CI and releases, installation on the station, the supervisor, HA updates, the
`installer/` rules and the crash report: pins, contracts between components and versions, and
external behaviour. Not here: the check commands and repository rules (AGENTS.md), the protocol for
live stations ([stations.md](stations.md)), hardware facts (the wiki and model docs, index at
[hardware.md, "Models"](hardware.md#models)); code behaviour is in the code, reasons in the docs.

## Build

Building is on Linux or WSL2. The daemon and its C/C++ dependencies are built by Bazel (Bazelisk,
Bazel 9.3.2); versions are pinned in the root `MODULE.bazel`: Rust 1.99.1 (matching the root
`/rust-toolchain.toml`), zig 0.14.1 with a cc-toolchain for `aarch64-linux-gnu` (glibc 2.36) and
`arm-linux-gnueabihf` (glibc 2.23, cortex-a53/VFPv4), and sendspin-cpp and its dependencies as
`http_archive` at the same revisions the former `third_party/fetch.sh` fetched (BUILD overlays in
`satellite/third_party/bazel/`). Rust, zig and C/C++ are downloaded by Bazel; rustup, cargo-zigbuild,
cmake and ninja are not needed. The installer is the same Rust workspace; to install, adb from
platform-tools.

Pulsar's crates are members of the shared root Cargo workspace: dependency pins are in `/Cargo.toml`
(`[workspace.dependencies]`), with one `Cargo.lock` and one `rust-toolchain.toml` for the whole
monorepo, and `crate_universe` reads them as `@crates//`. Shared lints are `[workspace.lints]` there;
Bazel passes them to `rust_clippy_test` through `extract_cargo_lints`. An upstream patch that changes
upstream manifests is ported by hand: versions from upstream `[workspace.dependencies]` are
added/updated in the root file, and the crate manifests keep `{ workspace = true }` (see `RICARDO.md`).

Host checks (fmt, clippy with `-D warnings`, unit/integration tests, golden files) are the same as in
the CI unit `pulsar-bazel`:

```sh
bazel test //projects/station/pulsar/satellite/... //projects/station/pulsar/installer/...
```

A cross-build for one architecture; the release passes the version and commit date:

```sh
version=$(node platform/ci/version.mjs --unit pulsar)
build_time=$(TZ=UTC0 LC_ALL=C git log -1 --format=%cd --date=format-local:'%b %e %Y, %H:%M:%S')
bazel build -c opt \
  --platforms=//platform/bazel/zig:aarch64_linux \
  --define=pulsar_version="$version" \
  --define=pulsar_build_time="$build_time" \
  //projects/station/pulsar/satellite:station_binary
```

(`armhf_linux` instead of `aarch64_linux` for the 32-bit userland.) `-c opt` gives `opt-level=3`,
thin LTO, `debuginfo=1` and `panic=abort`, like the Cargo release profile. `panic=abort` is enabled
only on the final `pulsar` for `:station` (host tests of the same triple are built with unwind and
are unaffected): a panic in a task ends the process, and the supervisor restarts the daemon rather
than leaving it half-working. Without `--define` the version and time are `unknown`; the host build
does not use the values.

Outputs of `satellite:station_binary`:

- `bazel-bin/projects/station/pulsar/satellite/pulsar` — stripped, this is what is installed on the
  station;
- `pulsar.debug` — the unstripped binary (symbols and debug info); `.gnu_debuglink` is written into
  `pulsar`, so `addr2line -f -e pulsar.debug <addr>` decodes a crash report (non-PIE, absolute
  addresses).

CI copies them to `satellite/build/<arch>/`; locally you can do the same `cp` (see the workflow) or
pass the path from `bazel-bin`.

`ssh/build.sh` builds dropbear and sftp-server for `pulsar-install --ssh` and the release archives.

When run from a checkout, the installer builds the daemon itself: it looks for `bazel`, then
`bazelisk` (mise installs only the latter), runs what it found from the Git root with `--disk_cache=`
and takes the output directory from `bazel info -c opt
--platforms=//platform/bazel/zig:<arch>_linux bazel-bin`. This is a deliberate difference from the
former Go code, which called `bazel` from `projects/station/pulsar` and read the local `bazel-bin`;
in the monorepo the symlink is at the root.

The binary version is the output of `node platform/ci/version.mjs --unit pulsar` passed in
`--define=pulsar_version`; the installer runs the same script and stops when it fails, for example
without Node or in a shallow clone. `VERSION` alone holds only `v<major.minor>`: the updater cannot
compare a binary built with it and replaces it with the latest release. The updater parses the
version as `vX.Y.Z[-N-g<hash>]` and checks the new binary's `--version` against the OCI tag version.
The build time is the HEAD commit's date in the C++ `__DATE__ ", " __TIME__` format, so rebuilding
the same commit does not change `option_env!` or cause a relink.

## CI and releases

Pulsar CI is split into two units. `pulsar-bazel` (`.github/workflows/_unit.yml`) is the host build,
`rustfmt`, `clippy` and tests: `bazel build //projects/station/pulsar/...` + `bazel test
//projects/station/pulsar/satellite/... //projects/station/pulsar/installer/...`. `pulsar`
(`.github/workflows/_native.yml`) is the Bazel cross-build of both architectures and the installer
(`pulsar-install`), `radio/build.sh` and `ssh/build.sh`. Tool versions are as in "Build" above;
`make check` is no longer duplicated.

A release is a merged Pulsar change: CI computes the version (`VERSION` holds only `v<major.minor>`,
the patch = the unit's commit count, `platform/ci/version.mjs`). PR CI (`_native.yml`) builds both
architectures at this version and radio and checks `--version` under qemu. A merge to `develop`
builds them again, and `_native-publish.yml` puts `pulsar-<arch>.bin`, `SHA256SUMS` and
`zigbee-*.ybl` into `ghcr.io/proflyder/pulsar-firmware:<version>`, moves `:latest` to the same
digest and attests it. `publish-oci.sh` never overwrites a version with different content unless it
gets `--replace`; a rerun with the same content only finishes the unfinished steps.
`station-updater` installs `:latest` on the station. GitHub Releases and tags are unused in the
monorepo. The layer names are a stable contract; depending on them:

| OCI layer | Who depends |
|---|---|
| `pulsar-<arch>.bin` (`aarch64`, `armhf`) | the updater: checks the layer digest, `SHA256SUMS` and `--version` |
| `zigbee-coordinator.ybl`, `zigbee-router.ybl` | unused in the Ricardo profile: Zigbee runtime is off (`FEATURES.zigbee = false`), the layers stay for upstream/the installer (`radio/out/zigbee-*.ybl`) |
| `SHA256SUMS` | the updater checks the `.bin` against it |
| `pulsar-<arch>.debug` | not in the OCI: a workflow artifact for decoding a crash report |

The computed version is passed to the build (`--define=pulsar_version=...`) and must match
`pulsar --version`; the updater offers only strictly greater `MAJOR.MINOR.PATCH`.
`pulsar-windows-amd64.zip`, `pulsar-macos-*.tar.gz`, `pulsar-linux-*.tar.gz` and `pulsar-install` are
no longer published from the monorepo; the installer is built in CI as a check (`installer/dist/`);
the macOS binary is built natively on a Mac.

## Install and station

```sh
cd projects/station/pulsar
cargo run -p pulsar-installer -- --list         # find stations and detect the model, install nothing
cargo run -p pulsar-installer -- <ip>[:port]    # install or update
```

`cwd` must be `projects/station/pulsar` (or a descendant): the installer looks for the payload
`satellite/deploy/boot.sh` beside it and up the working directory. In a checkout it first runs
`bazel build` itself (with `--ssh`, also `ssh/build.sh`). Flags are the usage in
[`../installer/testdata/usage.txt`](../installer/testdata/usage.txt) (taken from Go and compiled into
[`../installer/src/cli.rs`](../installer/src/cli.rs)).

**Model detection is three places that must agree:** the daemon (`detect_profile()` in
[`../satellite/crates/pulsar-model/src/detect.rs`](../satellite/crates/pulsar-model/src/detect.rs)),
the installer (`modelName()` / `abis()` / `stationCode()` and the Mini's special marker in `probe()`
in [`../installer/src/probe.rs`](../installer/src/probe.rs)) and
[`../satellite/deploy/boot.sh`](../satellite/deploy/boot.sh) (the `yandex,<codename>` codename list
from `/proc/device-tree/compatible`). The Mini has no `yandex,*` entry, and all three places require
BOTH signals: `/proc/device-tree/amlogic-dt-id` = `axg_s420_v03` and `deviceType=yandexmini` in
`/system/vendor/quasar/quasar.cfg` (why the id alone is not enough:
[mini.md, "Userland and storage"](mini.md#userland-and-storage)). A new model is added in all three
places.

**Build selection** (aarch64 or armhf) is in the docs near `abis()` in
[`../installer/src/probe.rs`](../installer/src/probe.rs). The rule: the second ABI in `abis()` is only
for a userspace actually seen on this model.

**`/data/pulsar` layout:** `pulsar`, `pulsar.prev`, `pulsar.bad`, `boot.sh`, `supervise.sh`,
`ctl.sh`, `state.conf`, `api_key`, `enabled`, `sendspin/`, `zigbee-coordinator.ybl`,
`zigbee-router.ybl` (Midi), `asound.conf` (Mini only).

- `.prev` is the supervisor's rollback target; `.bad` is the binary replaced by a rollback after a
  crash loop.
- `state.conf` format and `.prev` compatibility: [architecture.md, "state.conf and rolling back to
  .prev"](architecture.md#stateconf-and-rolling-back-to-prev).
- `api_key` is the ESPHome Noise PSK: base64 of 32 bytes, mode 0600. Written by HA auto-provisioning
  (over the API) or `ctl.sh api-key`. No file means the API is unencrypted; a corrupt file means the
  server runs but admits no client (fail closed, no fallback to plaintext); details in
  [`../satellite/crates/pulsar-esphome/src/key.rs`](../satellite/crates/pulsar-esphome/src/key.rs).
- `enabled`: while the file exists, `boot.sh` and the supervisor keep pulsar instead of the Yandex
  stack.
- `asound.conf` (Mini) is written only by the installer. An HA update changes only the binary and the
  radio images, so an edit to `satellite/deploy/asound.conf` reaches the station only on a re-run of
  `pulsar-install`.
- Outside `/data`, only `/etc/init.d/S99zpulsar` (autostart; written by the installer, rules in
  AGENTS.md, "Station safety").
- Log: `/tmp/pulsar.log` (`ctl.sh log N`; rotation: ["Supervisor"](#supervisor)). The path is a
  shared contract of `supervise.sh`, `ctl.sh`, the installer (health check) and `tools/station.sh`.
  `/tmp` is tmpfs: [hardware.md, "RAM and tmpfs"](hardware.md#ram-and-tmpfs).

**Boot chain:** busybox init → `rcS` (runs `/etc/init.d/S??*` in order with `start` and waits for
each) → the firmware script: `S97quasar` (Midi), `S99quasar` (Lite 2; Mini 2 per contributor data),
`S99onboot.sh` (Mini, per contributor data) → `onboot.sh` (adbd via `activate_adb.sh check`, quasar
in the background; returns) → `S99zpulsar` → `boot.sh` in the background → wait for quasar,
`/system/vendor/quasar/q stop` (`q` is on the Lite 2; Mini 2 per contributor data) → `supervise.sh`.
The Mini 3 (`bergamot`) is supported by `boot.sh` and the installer, but the Mini 3 firmware script
is not recorded. `boot.sh` leaves the Yandex stack alone without `enabled`, without an executable
`pulsar` and `supervise.sh`, on an unsupported model, and when it already ran in this boot or a
daemon or supervisor is running.

**Manual binary swap** (ssh after `pulsar-install --ssh`; via adb, `adb push`):

```sh
scp satellite/build/<arch>/pulsar root@<ip>:/data/pulsar/pulsar.new
ssh root@<ip> 'cd /data/pulsar && cp pulsar pulsar.prev &&
  mv pulsar.new pulsar && ./ctl.sh restart'
```

## Supervisor

[`../satellite/deploy/supervise.sh`](../satellite/deploy/supervise.sh) keeps the daemon running while
`/data/pulsar/enabled` exists. It judges a run of the daemon by its exit code and its length:

| The daemon ran | Exit code | What the supervisor does |
|---|---|---|
| 300 s or longer | 0 | restarts after 1 s, forgets earlier failures and an earlier rollback |
| 300 s or longer | not 0 | the same after 3 s |
| 5 to 300 s | 0 | restarts after 1 s; the run counts neither as a failure nor as a success |
| less than 5 s | any | a short failure |
| 5 to 300 s | not 0 | a short failure |

- After a short failure the restart waits 3 s, then twice as long each time, at most 30 s.
- Five short failures in a row roll back to `.prev`, if it exists and differs: the failed binary is
  kept as `.bad`, the count starts again. A missing or non-executable `pulsar` is replaced by `.prev`
  at once. The supervisor does this only once until a run of 300 s or a new binary.
- When `.prev` fails the same way, or there is nothing to fall back to, the supervisor removes
  `enabled`, starts the Yandex stack and exits with 1. `ctl.sh enable` turns pulsar on again.
- The supervisor itself exits with 0 when `enabled` is gone, 1 when it gave the speaker back or could
  not start safely (a daemon already runs, the binary cannot be identified, a test instance still
  holds Bluetooth), 143 on a signal.
- Before each start it restores a Bluetooth takeover that the last daemon left behind, and does not
  start any other binary or the Yandex stack until that succeeds. It also clears a
  [stuck dmix lock](hardware.md#stuck-dmix-lock).
- The log is rotated to `/tmp/pulsar.log.1` when it passes 1 MB, checked every 60 s and before each
  start.

The log-line contract (`supervise.sh`, the daemon crash report, the installer marker) with the
installer's health check (`health_check()` in
[`../installer/src/deploy.rs`](../installer/src/deploy.rs)): after the install marker the log has
`=== start`, and from the first of those there is exactly one such line (the new daemon), the `pulsar`
process is alive, and a failure is `=== CRASH` (written by the daemon), `=== exit` and
`=== supervise`. The line `=== alsa: removed stale dmix lock (…)`, which `supervise.sh` writes before
a start if it removed something, is normal cleanup and must not count as a failure.

### BusyBox only

`satellite/deploy/*.sh` and the remote `tools/station.sh` commands run in the Midi firmware's BusyBox
v1.36.1. There is no `stat` applet (`sh: stat: not found`: the supervisor did not identify
`/data/pulsar/pulsar` and did not start the daemon), and do not count on `realpath` or `timeout`
either. Replacements:

- owner, permissions, size: `ls -ldn` + `awk` (`file_meta`, `file_owner`, `file_owner_mode`);
- binary identity: `ls -Lidn`: inode, size and mtime (`file_identity`). The link count is excluded:
  the supervisor makes hard links to the binary itself;
- the canonical path: a loop over `readlink` without flags (`resolve_symlinks`), not `readlink -f`.

`bt_ownership_test` puts `stat`, `realpath`, `timeout` stubs ("not found") first on `PATH` and a
`readlink` that rejects flags: such a call fails CI.

Its `sleep` stub shortens only delays nobody depends on. `sleep 1` and `sleep 2` bound waits for real
processes (supervisor start, test launch, exec, exit), so they keep their real length and return as
soon as the awaited state appears. Compressing them to 10 ms turned the scripts' 3 s limits into
30 ms and failed on a busy runner with `supervisor did not start`.

## Updates from HA

`pulsar-update`, the "Firmware" and "Auto update" entities; user-facing behaviour is in README,
["Update from Home Assistant"](../README.md#update-from-home-assistant). What must not break:

1. **Asset names** are stable, see ["CI and releases"](#ci-and-releases).
2. **Finding the latest release** is the OCI manifest
   `https://ghcr.io/v2/proflyder/pulsar-firmware/manifests/latest` (anonymous pull token), the
   `org.opencontainers.image.version` annotation and layers by `org.opencontainers.image.title`. The
   GitHub REST API and GitHub Releases are not used: the 60-requests-an-hour limit per public IP is
   exhausted by stations behind a shared VPN / CGNAT exit. The client is `reqwest` (HTTP/1, rustls
   with the ring provider) with roots from the firmware CA bundle.
3. **The `update_attempt=<tag>` marker in `state.conf`** is written to disk before the binary swap
   and cleared by the new binary, if its version equals `<tag>`, after 5 minutes of uptime. That is
   `LONG` in `supervise.sh`: a shorter run counts towards the rollback, so clearing earlier would
   let the rolled-back version install the same release again. Change `UPDATE_STABLE_MS` (controller
   `mod.rs`) and `LONG` together. A marker left under a different version means the release did not
   take: a `supervise.sh` rollback or a fatal install error (`UpdateError::fatal`,
   `pulsar-update/src/error.rs`; after a non-fatal one the marker is cleared). Auto update no longer
   installs that tag (by hand it can). Different daemon versions read and write the key.

## installer/ rules

- `installer/` is the crate `pulsar-installer` in the root Cargo workspace, binary `pulsar-install`.
  It is the only host-side installer.
- Dependencies are only `[workspace.dependencies]` (plus `zip`/`ureq` for the platform-tools
  archive); of host tools, only adb (plus `node`, `bazel` and `ssh/build.sh` in a checkout).
- Commands on the station are busybox sh strings via `Adb::sh` in
  [`../installer/src/adb.rs`](../installer/src/adb.rs) (adb shell + the `__rc=` marker); one command
  is at most 4 KB on these firmwares, a limit `ProcessAdb` checks.
- `adb shell` on the station firmwares is a pty: the output has `\r`, the channel is not binary-safe
  (binary data only via `adb push` / `adb pull`), and the exit code is always 0 (the real one is
  carried by the `__rc=` marker).
- The pure parts (the init-script text, the rootfs-protection check, the `rootkeeper.sh` cleanup) are
  covered by the tests in [`../installer/src/scripts.rs`](../installer/src/scripts.rs); the
  `installer/testdata/` fixtures are taken from the Go version before it was removed, and the deploy
  adb-command sequence is checked against them.

## Diagnostics

On a crash the daemon writes a report to the log (`/tmp/pulsar.log`) starting with `=== CRASH`. The
contract: the binary is built non-PIE (`-C relocation-model=static`), so the addresses in the report
are absolute and are decoded with `addr2line -f -e` only against the `pulsar.debug` of the same build
(`satellite/build/<arch>/pulsar.debug`; for a release, the `pulsar-<arch>.debug` asset). The report
format is [`../satellite/crates/pulsar/src/crash.rs`](../satellite/crates/pulsar/src/crash.rs) (the
header and field writing in the handler); the decode procedure is the skill `crash-decode`.
