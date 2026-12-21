# AGENTS.md

pulsar is a native Rust daemon in place of the Yandex stack (`maind`) on rooted Yandex Stations:
Home Assistant over the ESPHome Native API, Music Assistant over Sendspin, and the Zigbee radio on
the Midi. Proprietary firmware libraries are loaded with `dlopen` from the station and never copied
into the repository. The documentation (`README.md`, `docs/`) is in English.

## Harness

- The canon for agents is this file and `.agents/skills/<name>/SKILL.md` (the
  [agentskills.io](https://agentskills.io) format: frontmatter `name`, `description`).
- There are no per-agent dev configs in the repository: do not create `CLAUDE.md`, `.claude/`,
  `.codex/`, or nested `AGENTS.md`. Tool-specific symlinks are not committed: read `.agents/skills/`
  directly.
- Pulsar CI and release are not in this directory but in the monorepo's root `.github/workflows/`
  (`_unit.yml` for host checks, `_native.yml` for cross-builds and the shared `deploy-home.yml`).
- Keep `AGENTS.md` ≤ 16 KiB (some agents have a 32 KiB read limit). Only rules for any task here;
  new facts go in `docs/`.

| skill | when |
|---|---|
| `station-test` | any action on a live station: lock, `stop`, a test instance, a live swap, `cleanup` |
| `add-station-model` | a new station model: read-only data collection, measurements, `Model`, installer, `boot.sh`, docs |
| `zigbee-radio` | building and flashing the Midi radio images, `zigbee_probe`, reading via `tools/deconz_read.py` |
| `crash-decode` | decoding `=== CRASH` from the log via `addr2line` and `pulsar.debug` |
| `release` | publishing the OCI artifact to GHCR (the version is computed by CI; `VERSION` is major.minor only) — only on an explicit user request |
| `pre-publish-review` | mandatory before `git push`, `gh pr create` and a `v*` tag |

## Where to look

| task | doc | skill |
|---|---|---|
| daemon code: crates, execution model, FMA, `state.conf`, ports | [docs/architecture.md](docs/architecture.md) | — |
| voice: HA voice assistant, stock maind, arbitration, pre-roll | [docs/voice.md](docs/voice.md) | — |
| hardware: the model and wiki index, Yandex libraries, a new model; model facts in `docs/<model>.md` | [docs/hardware.md](docs/hardware.md) | `add-station-model` |
| Zigbee (Midi), `radio/` firmware | [docs/zigbee.md](docs/zigbee.md) | `zigbee-radio` |
| Bluetooth speaker: output ownership, supervisor, status, AVRCP | [docs/bluetooth.md](docs/bluetooth.md) | `station-test` |
| build, CI, installer, supervisor, updates, release, crash | [docs/development.md](docs/development.md) | `release`, `crash-decode` |
| tests on stations | [docs/stations.md](docs/stations.md) | `station-test` |
| user-facing behaviour | [README.md](README.md) | — |

Directories: `satellite/` — [docs/architecture.md, "Workspace"](docs/architecture.md#workspace);
`installer/`, `satellite/deploy/`, `ssh/` — [docs/development.md](docs/development.md); `radio/` —
[docs/zigbee.md](docs/zigbee.md); `tools/` — [docs/stations.md](docs/stations.md) and the skill
`station-test`.

## Build and checks

```sh
bazel test //projects/station/pulsar/satellite/... //projects/station/pulsar/installer/... # fmt, clippy -D warnings, tests
bazel build //projects/station/pulsar/satellite/crates/... # all src/bin tools
bazel build -c opt --platforms=//platform/bazel/zig:armhf_linux \
  --define=pulsar_version="$(node platform/ci/version.mjs --unit pulsar)" \
  //projects/station/pulsar/satellite:station_binary  # one architecture
bazel test //projects/station/pulsar/installer/...  # installer: tests, fmt, clippy
radio/build.sh
ssh/build.sh
```

- Tool versions, outputs and the binary version: [docs/development.md,
  "Build"](docs/development.md#build).
- `bazel test //projects/station/pulsar/satellite/...` must pass. Host tests cover the Rust crates
  and the installer; hardware behaviour is verified on the station (skill `station-test`). The same
  checks (both architectures, installer, radio, ssh) run in the CI units `pulsar-bazel` and `pulsar`
  in the root `_unit.yml`/`_native.yml`.
- Before `git push` and a PR, pass the skill `pre-publish-review` to a clean round within the
  monorepo rules.

## Code rules

- **Actors and non-blocking handles** — [docs/architecture.md, "Execution
  model"](docs/architecture.md#execution-model).
- **`unsafe` and libc** only in the modules from
  [docs/architecture.md, "Execution model"](docs/architecture.md#execution-model), item 8.
- **Do not add or remove `mul_add`** — ["Floating point (FMA)"](docs/architecture.md#floating-point-fma).
- **`state.conf` compatible with `.prev`** — ["state.conf and rolling back to
  .prev"](docs/architecture.md#stateconf-and-rolling-back-to-prev).
- **Dependencies** are pinned to an exact version in the root `[workspace.dependencies]`
  (`/Cargo.toml`); a new external dependency only with a justification.
- **Architecture-specific code** in full, with every helper, under `#[cfg(target_arch = …)]`: no
  dead code on other targets (`clippy -D warnings` on the host and both station targets).
- **No code comments** in any language (the monorepo rule, `AGENTS.md`): the explanation, invariant
  or reason goes into the subsystem's doc, not a comment.

## Documentation

- Do not restate code behaviour in docs; the reason for a decision goes in the subsystem's doc.
- Docs hold only hardware, external systems (HA, ESPHome, maind, Yandex libraries, the Zigbee stack,
  GitHub), inter-component contracts, rules and navigation.
- Each fact in one place, the rest reference it (`docs/<file>.md, "<section>"`; anchors must
  resolve). A new fact goes in its subsystem's doc; `AGENTS.md` holds only rules for any task.
- Hardware facts (SoC, kernel, chips and buses, sysfs names, button codes) come from the hackalice.me
  wiki (model pages in [docs/hardware.md, "Models"](docs/hardware.md#models)) and are not repeated in
  docs. A model doc holds only what the wiki lacks: measurements, contracts and specifics the code
  rests on, verification status. On a conflict with the wiki, keep your fact only if a maintainer
  measurement (Midi, Lite 2) or a contributor's raw output backs it, marked "conflicts with the
  wiki"; otherwise remove it.

## Git

Pulsar's code lives in the monorepo (`projects/station/pulsar/`), so the Git process is shared: the
root [`AGENTS.md`](../../../AGENTS.md), "Git and pull request", and
[`docs/GIT.md`](../../../docs/GIT.md). The rules in this file and in `.agents/skills/` concern Pulsar
itself; the Git process, branches, PRs and releases are defined by the monorepo.

- A working branch `<type>/<name>` from a fresh `origin/develop`; a PR to `develop` only as a
  squash-merge with a green `ci-ok`. A direct push to `develop` and tag pushes are forbidden
  (pre-push hook).
- The monorepo publishes no GitHub Releases and pushes no tags. A Pulsar release is a Pulsar change:
  PR CI builds both architectures with the computed version (`VERSION` holds only major.minor, the
  patch is counted by `platform/ci/version.mjs`) and publishes `tree-<hash>` with provenance; a
  merge to `develop` only promotes that digest to the versioned `ghcr.io/proflyder/pulsar-firmware`
  tags, and `deploy-station` rolls it out to the station; there is no rebuild.
- Upstream `Morvex885/pulsar` is merged by hand as a patch (`git diff vA..vB` → `git apply -3
  --directory=projects/station/pulsar`), then an ordinary PR. There is no nested checkout or snapshot
  script anymore.
- Personal data stays out of the repository: no real IPs, MACs, serials, Wi-Fi names, tokens or
  station logs. The address placeholder is `192.0.2.10` (TEST-NET-1).
- `backup/`, `dump/`, `re/`, `ref/`, `satellite/build/`, `satellite/target/`,
  `satellite/third_party/src/` are in `.gitignore`, do not publish them. Proprietary libraries, models
  and firmware configs too.
- Commit authorship and messages follow the root `docs/GIT.md`; there is no separate script or
  `commits` job in the monorepo.

## Station safety

- **Do not break root adb.** Do not touch adbd, the `/data/quasar/activate_*` markers or
  `/data/quasar/rootkeeper.sh` (owned by the root method): the installer only removes the hook lines
  that its old versions added, and never creates, deletes or otherwise changes the file.
- **Do not change the rootfs (`/system`, `/etc`)**; everything persistent lives in `/data`. The one
  exception is `/etc/init.d/S99zpulsar`: the installer writes it, and only after checking the rootfs
  is not protected (`rootfs_guard` in `installer/src/scripts.rs`; [docs/development.md, "Install and
  station"](docs/development.md#install-and-station)).
- Protecting the station from Yandex OTA firmware is not pulsar's job (the station owner / root
  method). An OTA that replaced the system partition removes `S99zpulsar`; a re-run of the installer
  restores it if the rootfs check allows the write.
- Several devices may share one adb server: always `adb -s <serial>`.
- Over adb, binary data only via `adb push` / `pull`; do not trust the `adb shell` exit code
  ([docs/development.md, "installer/ rules"](docs/development.md#installer-rules)).
- Before replacing the binary, keep the working one as `.prev` — the automatic rollback rests on it.
  Manual exit: `.prev` or `ctl.sh disable` (starts the Yandex stack).
- Do not open the ESPHome API to a station Home Assistant uses: test on a separate binary on another
  port with the service stopped (`ctl.sh disable` or stop the supervisor).
- Without the owner's consent, no volume changes or test sounds on a live speaker; sound tests cap
  the volume: ≤ 0.2 on the `Mixer` scale, raw ≤ 82; higher only with the owner's explicit permission.
- `/tmp` is a small tmpfs (sizes in [docs/hardware.md, "RAM and tmpfs"](docs/hardware.md#ram-and-tmpfs)):
  remove test files.
- Live tests only per [docs/stations.md](docs/stations.md) (lock, test instance, cleanup); the
  procedure is the skill `station-test`.
