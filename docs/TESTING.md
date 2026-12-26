# Testing

Tests live next to their code; `platform/quality/` holds shared checks and the
audit; E2E lives in `projects/<project>/e2e/`. There is no root tests
directory.

## Quick start

```bash
python3 -m pip install -r requirements-test.txt
mise run test          # hermetic, no network or station; the gate
mise run test <unit>   # one CI unit (list: mise run units)
mise run test:bazel    # bazel test //...
mise run test:e2e      # live HA/BLE, read-only; needs tokens
mise run check         # pre-push: test + audit + Gitleaks
```

`mise run test:e2e` needs `HA_URL` and `HA_TOKEN`, optionally
`STATION_CONTROL_TOKEN`; `STATION_E2E_MUTATE=1` and `STATION_E2E_AUDIO=1` enable
the mutating and audio tests. The audio test sets a short low-volume alarm,
says stop and resumes; teardown restores source and volume. CI and quality
checks run on Node 20+ (`node --test`) without npm dependencies.

`mise run test` runs `platform/quality/run-tests.sh`: the suites of every Python
and JS unit in `units.mjs`, the platform tests, the `home-deploy` cargo tests and
the deploy control test. Bazel and native units are not included.

Python tests use stdlib `unittest`: `python3 -m unittest discover -s <dir> -p 'test_*.py'`. `-s` puts
the directory on `sys.path` and tests import their neighbour module by name, so
running one file from the root fails on import. That is expected; run it like
this:

```bash
python3 -m unittest discover -s projects/home/kubernetes/openbao -p 'test_*.py' -v
```

Voice sentences have two matchers. `test_custom_sentences.py` uses its own, which
knows the built-in media search but accepts a missing space and only digits in
number ranges. `test_hassil_sentences.py` runs the same phrases and spoken numbers through `hassil`,
the library Home Assistant uses. Keep its version in `requirements-test.txt` equal
to the `conversation` manifest of the installed HA. The other built-in intents
are not loaded in either.

## Layers

| Layer | What it checks |
|---|---|
| HA static | YAML, duplicate keys, entities/services/scripts, Jinja, intents |
| agent-host | instance config (`runner_tests`), chart and overlay (`test_chart.py`), API, Telegram, shared chats; the voice sanitizer is in voice-proxy |
| Egress guard | IPv4/IPv6 allowlist, NTP, idempotency |
| Static gates | shell syntax, ShellCheck errors, Python syntax, secret patterns, `projects/home/kubernetes` workloads versus the report catalogue, `kustomize build` of the Flux directories |
| Scheduler / HA bridge | SQLite store/tick/planner, Connect API, auth, queues, at-least-once, ledger |
| BLE gateway | token, Wi-Fi validation/rollback, WPA, GATT, HTTP auth/status |
| Windows logon provider | protocol/HMAC/config vectors, PE exports/imports, install scripts, on-PC self-test |
| Heartbeat Worker | grace logic, auth, KV transitions, Telegram (mocks) |
| MCP gateway | Rust unit tests (fake backends), catalogue versus RBAC, fake SSH |
| Voice routing | `solutions/voice-proxy`, `test_voice_routing_contract.py`, `test_bb_dispatch.py` |
| Pulsar | `bazel test //projects/station/pulsar/...` (fmt/clippy/tests, Linux) and the `aarch64`/`armhf` cross build |
| HA / gateway live | API, entities, text intents, bearer auth, method guards |

`KustomizeNamespaceTests` (`platform/quality/test_static.py`) runs
`kustomize build` (or offline `kubectl kustomize` with `KUBECONFIG=/dev/null`)
over every `projects/home/kubernetes/*/manifests` directory that Flux applies
without `targetNamespace`; each namespaced resource must set
`metadata.namespace`. Cluster-scoped kinds are an allowlist in the test;
fixtures are in `platform/quality/testdata/kustomize/`.

## Services and voice

Service tests are hermetic: SQLite in a temp dir; HA, Connect, SSH and the bb
plugin are local fakes. `bazel test //platform/deploy-rs:parity` compares the
fake kubectl argv and payloads with frozen fixtures.

`projects/home/e2e/run-scheduler-smoke.sh` is a process-level E2E of the
scheduler and bridge (real binaries, fake HA on loopback): auth reject, timer to
FIRE to fake HA to DELIVERED, a generic task in queue `tasks`, STOP. It does not
check real sound.

A live voice route check is a quiet `conversation.process` through the builtin
agent (`conversation.home_assistant`), verified with
`ListSchedules`/`ListTimers`. An assistant turn through HA (real model, uses
quota): `STATION_E2E=1 HA_ASSISTANT_AGENT_TEST=1 python3
projects/home-assistant/e2e/live_ha.py -v`. The agent-host `/health` does not
prove that `conversation.assistant` is registered in HA.

## Pulsar

Targets are incompatible with macOS and skipped there (`target_compatible_with`);
real tests run on Linux. `clippy` uses the root `[workspace.lints]`
(`extract_cargo_lints`), so Cargo and Bazel report the same warnings. The cross
build writes `pulsar` (stripped, `.gnu_debuglink`) and `pulsar.debug` to
`bazel-bin/.../satellite/`; the version comes from
`node platform/ci/version.mjs --unit pulsar`.

## Android

All Android targets need `--config=android` (decision 50).

- Robolectric tests: one `robolectric_test` per module
  (`home_android_local_test` with `test_classes`). The macro generates a JUnit
  suite and android-all is shared
  (`//platform/android:robolectric_android_all_sdk35`). Pure JVM tests stay
  `kt_jvm_test`. `JavaDeployJar` is tagged `no-cache`: deploy jars (about 240 MB
  each) stay out of the disk cache, and only `warm-android` (`bazel test` plus GC
  to 4 GB) writes the Android CI cache under `bazel-android-<os>-shared-*`.
- Heavy `robolectric_test` targets are sharded: `shard_count` on
  `home_android_local_test` (default 1; 3 for `app` and `core/designsystem`, 2
  for modules whose test runs longer than about 20 s). Shards are separate JVMs
  over one deploy jar; the Bazel JUnit runner filters by
  `TEST_SHARD_INDEX`/`TEST_TOTAL_SHARDS`, so each test lands in exactly one
  shard. A shard costs about 5 s of Robolectric startup, so shard only targets
  longer than about 20 s. Tests must not depend on order or neighbour classes:
  shared files only in `TEST_TMPDIR`/`filesDir`, ephemeral ports.
- Each Robolectric JVM gets `-Xmx1g` and reserves `resources:memory:1536` from
  Bazel, so parallel tests fit the runner's memory. In CI (4 vCPU, 16 GB) the
  `android-app-tests` step runs with `--local_test_jobs=4`; no persistent
  workers for tests.
- Every `*_test` under `projects/mobile/android/**` belongs to `android_tests`
  or a unit's `test_targets` (`apk_*` tests go to `android-app` because they
  need an arm64 APK that the test job does not build); otherwise
  `mise run ci:units` (`androidSuiteCoverageProblems`) fails.
- `android_lint` (needs `cmdline-tools;23.0`) and `detekt` are separate CI
  units, not in `android_tests`. Lint uses partial analysis: a cacheable
  `AndroidLintAnalyze` action per module and `--report-only` in the test, so a
  change to one module reanalyses only that module. Errors are counted from the
  XML report.
- `AndroidDesignSystemTests` in `platform/quality/test_static.py` forbids
  `Widget.*` styles and unstyled components outside `core/designsystem`; see
  `projects/mobile/android/core/designsystem/README.md`.

## BLE gateway

Live check with `STATION_CONTROL_TOKEN` (from
`/data/quasar/ble-gateway/control-token`) and
`STATION_GATEWAY_URL=http://192.0.2.13:8099`, then `mise run test:e2e`.
Read-only: 401 without a token, `/status`, 405 on wrong methods.

## Windows logon provider

In `solutions/windows-logon-provider`: `run-tests.sh` runs host vectors and
rustfmt/clippy (host and Windows); `build.sh` cross-builds, zeroes the PE
timestamp and checks exports/imports (`pe_artifacts.py`); the Python tests check
the install script contract. On the PC: `.\cp-selftest.exe`. Live checklist:
"turn on the PC" reaches the desktop without a PIN; the button gives a normal
logon; with wakegrant down there is a normal logon without the tile.

## Not automated

Real BlueZ/ALSA/Wi-Fi rollback on the station, Pulsar install outside the
updater, microphone/ASR, real sound. A structural HA check is not runtime
coverage.

## CI (GitHub Actions)

Reasons: `DECISIONS.md` 36, 49 to 51, 54, 59.

| Trigger | Wrapper | Reusable |
|---|---|---|
| `pull_request` to `develop` | `ci.yml` (publishes `ci-ok`) | `_ci.yml` |
| `workflow_dispatch` (all units) | `ci-manual.yml` | `_ci.yml` |
| `workflow_dispatch` (Android release) | `android-release.yml` | `_android.yml` + `_android-release.yml` |
| `push` to `develop` | `deploy-home.yml` | `_deploy-home.yml`, then `_unit-publish.yml`, `_native-release.yml` (`_native.yml`, then `_native-publish.yml`) |
| `workflow_dispatch` (Flux now) | `deploy-now.yml` | composite `flux-receiver` |
| `workflow_dispatch` (rebuild, `develop` only) | `deploy-services.yml` | `_unit-publish.yml`, `_native-release.yml` |
| `schedule` (cleanup) | `cleanup.yml` | `_cleanup.yml` |
| `workflow_dispatch` (cleanup, dry run) | `cleanup-manual.yml` | `_cleanup.yml` |

A push to `develop` does not run CI: only PRs with a green `ci-ok` land there.

### Rule: one trigger per workflow

Exactly one event in `on:`. Reusables are only `_*.yml` with `workflow_call`
and never branch on `github.event_name`; callers pass explicit inputs (`mode`,
`dry_run`, `publish`, `distribution`, `save_cache`). A new trigger is a new thin
file calling an existing `_*.yml`; shared steps are a composite action in
`.github/actions/<name>/`. Checked by `workflowTriggerProblems`
(`mise run ci:units`).

### Rule: the caller grants the reusable's permissions

The caller job's permissions (job-level, else workflow-level, else none) must
be at least the union of the permissions of every job in the reusable,
recursively, by `none < read < write`. Otherwise GitHub fails with
`startup_failure` before the run starts, and `actionlint` does not catch it.
Checked by `workflowCallerPermissionProblems`.

### Rule: parallel steps and a full report

Independent steps of a job run as GitHub Actions background steps
([changelog 2026-06-25](https://github.blog/changelog/2026-06-25-actions-steps-can-now-be-run-in-parallel),
[`background`](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idstepsbackground),
[`wait`](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idstepswait),
[`wait-all`](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idstepswait-all)):

- Setup (Java, Android SDK, mise, cache restore, Nexus, apt) runs with
  `background: true`, then `wait-all:`. `setup-bazel` overwrites
  `~/.bazelrc`, so it runs as a normal step before the background
  `bazel-repository-cache` and `nexus-cache`, which append to it.
- `mlugg/setup-zig` walks community mirrors, and a dead mirror
  (`connect ETIMEDOUT`) holds the step until timeout. So the background
  `Set up zig` has `continue-on-error: true` and `timeout-minutes: 3`, and after
  `wait-all:` the same action reruns with the fixed
  `mirror: https://pkg.hexops.org/zig` if `steps.zig.outcome != 'success'`.
- Independent checks (quality, native test and build) are background steps or
  steps with `continue-on-error: true`. After `wait-all:` the report step
  `platform/ci/step_report.mjs` (from `toJSON(steps)`) writes a table to
  `$GITHUB_STEP_SUMMARY` and fails listing every failed check. No fail-fast: a
  failed check does not stop the others.
- Bazel never runs in parallel steps on one output base (the server holds a
  lock); parallelism is inside one invocation. Android units build and test
  everything with one `mise run ci:unit <unit>`. All affected Linux Bazel units
  (`platform: "bazel"`) share one job `bazel-linux` in `_ci.yml` and one
  `mise run ci:union <unit...>`: `bazel test --keep_going
  --build_tests_only=false --target_pattern_file=...` over the union of the
  units' tests and build targets with `--platforms=//platform/bazel:linux_amd64`.
  The Rust/Bazel cache is restored once (`bazel-rust-Linux-warm-*`), and the same
  server then builds the affected images with `build-images.sh --push false`. In
  `ci:union` tests under a build pattern (`//packages/rust/...`) run, not just
  build. A single `ci:unit` still passes foreign tests under the pattern
  (`bazel query 'tests(set(P)) except set(T)'`) as negative `-//label`s. Bazel
  treats an explicitly named incompatible target as an error but skips one
  matched by a pattern (BEP `aborted: SKIPPED`), and the report does not count
  that as a failure. `platform/ci/bazel_report.mjs` reads the BEP and groups
  failed targets by kind (`build`, `test`, `lint`, `detekt`, `clippy`, `format`,
  by target name) with the tail of each `test.log`/stderr.
- At most 10 background steps at once, each with an `id` and closed by
  `wait`/`wait-all`; no `parallel:` (actionlint does not check nested steps);
  no background steps in composite actions. Checked by
  `workflowParallelStepProblems`.
- actionlint 1.7.12 does not know `background`/`wait-all`; `mise run
  lint:actions` ignores exactly those two messages, and
  `workflowParallelStepProblems` checks the structure.
- `mise run test <unit>` for a Python unit runs every suite and prints the
  failed ones (it stops only on the preparatory `home-deploy` build).
- Matrices always use `fail-fast: false`.

### Unit routing

The unit of execution is a unit in `platform/ci/units.mjs`, the only source for
`id`, `platform`, `paths`, commands, Bazel roots, `invalidations` and `deploy`.
Workflows run the same `mise run test|build <unit>` as a workstation.

| Platform | Reusable | What it does |
|---|---|---|
| android | `_android.yml` | one `bazel test --keep_going` per job: APK, `apk_*` tests and the distribution version (`android-app`), tests (`android-app-tests`), Android Lint and detekt (`android-app-lint`) in parallel (decision 66); Bulb JNI `.so` and APK fixture (`bulb-android`); report by check kind; APK artifact |
| bazel-linux | job in `_ci.yml` | every affected Linux Bazel unit: one `bazel test --keep_going` (`ci:union`), images without push on the same server, `bazel_report.mjs` per target; `contents: read` only |
| unit | `_unit.yml` | Python units with images: tests and image build without push; `contents: read` only |
| unit publish | `_unit-publish.yml` | develop only: build and push `1.0.<N>` images plus attestation (`packages`/`attestations: write`) |
| python | `_python.yml` | all affected Python units in one job |
| js | `_js.yml` | `node --test`; a unit with `js.typecheck` (`bb-profiles`) also runs `npm ci` and its `typecheck` script |
| native | `_native.yml` | cross build, `SHA256SUMS`, artifact; publishes nothing. In PR CI `macos_test` of a unit runs on the built artifact on a macOS runner (`code-index-release`, `mac-node-bundle`), only when the unit's own `paths` changed, the same condition as for a release: GitHub sometimes has no macOS runner for hours, and a shared `Cargo.toml` edit must not wait for one. A merge skips it. `windows_test` does the same on a Windows runner (`windows-owner`, `agent-hub-windows`: the tests of the guard and the T3 Code adapter, `windows-node-bundle`: the whole life of a node, also with the real T3, under an ordinary account because the node refuses an administrator) |
| native release | `_native-release.yml` | develop only: `_native.yml`, then `_native-publish.yml` for one unit, so a failed unit does not block the others |
| native publish | `_native-publish.yml` | called by `_native-release.yml`: `publish-oci.sh` with version tags from the same run's artifact, plus attestation |
| quality | `_quality.yml` | audit, lint:comments, static (including the manifest workload/catalogue check and the Flux namespace gate), ci:units, test:ci, shellcheck, actionlint, Gitleaks, in parallel, always; fails listing every failure |

What is affected:

- android/bazel: Bazel reverse dependencies (`bazel query`, loading phase, no
  JDK/SDK). A changed file is a `rule-input`; a new or deleted file, `BUILD` or
  `.bzl` means the whole package.
- `Cargo.lock`/`crate-universe.lock` are compared structurally; changed crates
  map to Bazel rdeps. `packages/rust/**` selects only units whose targets are
  affected.
- python: `paths`; `voice-runtime` also the rdeps of its images. native: `paths`
  plus the rdeps of its roots.
- An affected label belongs to the deepest routing root: targets
  `//solutions/bulb/engine` and `//solutions/bulb/android` do not select unit
  `bulb` with root `//solutions/bulb`. A unit's `paths` do not cover nested
  packages of other units, only its own files and inputs it depends on.
- `*.md`/`*.mdx` select no build, test or deploy units (`routableChanges` in
  `affected.mjs`), except paths a unit or invalidation lists with an
  `.md`/`.mdx` pattern (`docs/SECRETS.md` for `workstation`, READMEs with
  contract tests). Markdown that goes into an image or is read by a test must
  be added to the unit's `paths` explicitly. `quality` and `ci-ok` always run;
  `docs_only` is computed from the full change list.
- `ci_scripts.mjs` routes `platform/ci/**` and `platform/mise-tasks/**`. Files
  reachable from `.github/workflows/ci.yml` through `uses: ./...`, `platform/...`
  paths, `mise run <task>` and relative imports (except the `_quality.yml`
  branch) select every unit without deploy; the rest (operator tools such as
  `safe-merge.mjs`, `pr/merge.sh`, deploy/cleanup-only scripts and tests)
  select only `quality`. A glob like `platform/ci/*.test.mjs` is not a
  reference. `ci_scripts.test.mjs` fails if a workflow script is classified as
  an operator tool.
- The PR base is `HEAD^1` of the merge commit, not `pull_request.base.sha`
  (which would pull other PRs into the diff); for push it is
  `github.event.before`.

Fallbacks only ever select more, never nothing: `MODULE.bazel`, `.bazelrc`,
`.bazelversion`, `BUILD.bazel`, `platform/bazel/**` select every unit. Narrow
exceptions (`affected.mjs` compares structurally and goes global when unsure):
the Maven extension in `MODULE.bazel` selects only android; Rust/zig/crate_universe
select native and bazel; a `.bazelrc` diff in cache/output flags only selects
quality; `platform/bazel/zig|windows/**` selects native;
`platform/android/android.bazelrc` selects android. A `bazel query` error selects
every android/bazel/native unit; an unknown base selects everything; an empty
diff selects only quality.

`android-distribute` (outside `ci-ok`) signs the ready `android-app-unsigned`
with the release key, distributes it, and uploads the signed APK as artifact
`android-app-apk`, only when a real app input changed
(`projects/mobile/android/**`, `packages/kotlin/**`, `platform/android/**`, the
Maven part of `MODULE.bazel`).

`platform/ci/check_units.mjs` (`mise run ci:units`) fails on: duplicate ids,
empty or too broad `paths`; an android unit without roots or targets; a
deploy unit that does not own the `BUILD.bazel` of its images; a
python suite without `test_*.py`; a tracked
`*.rs`/`*.py`/`*.kt`/`*.js`/`*.mjs`/`*.sh`/`*.bzl`/`BUILD.bazel` that belongs
to no unit; a GHCR write without login; a caller granting fewer permissions than
its reusable; a `_ci.yml` job missing from the `needs` of job `gate` (except
`android-distribute`), so its failure would not turn `ci-ok` red
(`gateCoverageProblems`); a PR able to write the Actions cache
(`workflowCacheWriteProblems`). A new unit is an entry in `units.mjs`.

Only `develop` writes Actions caches (decisions 49, 81); otherwise PR writes
evict the `warm` caches from the 10 GB limit. After writing, `deploy-home`
deletes older entries of the same key family (`bazel-android-<os>-shared-`,
`bazel-rust-<os>-warm-`, `bazel-repo-android-<os>-`, `bazel-repo-rust-<os>-`)
through `.github/actions/cache-prune` and logs the deleted list. In workflows
that PR CI calls, `actions/cache` is forbidden (only `actions/cache/restore` and
`actions/cache/save` with `if:` on `save_cache` or `develop`); `.github/actions/mise`
sets `cache_save`, `mlugg/setup-zig` `use-cache`, `setup-bazel` `cache-save`.
`_deploy-home.yml`, `_unit-publish.yml` and `_native-publish.yml` run only from
`develop` and are exempt. One exception cannot be turned off: on a miss
`setup-zig` always saves the compiler tarball (`setup-zig-tarball-*`, about
50 MB, one key per version); once `develop` has saved it, PRs only read it.
`warm-android` keeps its disk cache under 4 GB and `warm-rust` under 8 GB
(measured uncompressed; Actions stores them compressed). Bazel collects garbage
only in an idle server, so both pass `gc_idle_delay=0s` and
`.github/actions/disk-cache-limit` waits for the collector before it stops the
server; a cache still over the limit fails the job.
Native jobs have no Bazel disk cache: the `warm` caches leave no room for it in
the limit, so only the repository cache is restored.

Traps in the CI scripts:

- `setup-bazel` leaves `~/.bazelrc` without a trailing newline, so every action
  that appends to it starts with `\n`.
- `upload-artifact` drops the common parent directory of the files, so
  `SHA256SUMS` holds names relative to that directory.
- `build-images.sh` builds `home-deploy` for the same platform as the images to
  keep one Bazel analysis, and `push-image.sh` compares the pushed digest with
  the built one. The `home-deploy` image itself is published only by unit
  `scheduler`.

### Required check and release

`ci-ok` (`if: always()`) is the only required check on `develop`: green only if
every dependent job is `success` or legitimately `skipped`
(`platform/ci/ci_gate.mjs`; the `gate` step summary lists every job). PR CI
publishes nothing. `deploy-home` on push to `develop`: `plan` routes
`github.event.before..sha` (`affected.mjs`; an unknown base or routing error
selects every unit, and native versions already in the registry are skipped) and describes the matrix through `rebuild.mjs`; `images`
(`_unit-publish.yml`) builds the affected images and publishes `1.0.<N>` with
provenance; `native` (`_native-release.yml`) builds and publishes each native unit
whose own paths (`publish_when`, else `paths`) changed; `notify-flux`
calls the Receiver. Flux image automation writes images to `deploy/home-apps`
and `station-updater` updates the station (decisions 54, 76, 77, 79).
`deploy-home` has no concurrency group: each merge builds its own set, versions
from different merges never collide, and Flux takes the highest. Shared inputs
rebuild and test a native unit in PRs without publishing.

### Local reproduction

```bash
mise run ci:affected --base HEAD~3 --head HEAD
platform/ci/affected.sh --changed-file solutions/scheduler/crates/scheduler/src/store/tick.rs
platform/ci/affected.sh --all
mise run ci:units
mise run test:ci
```

`affected.sh` only reads Git and the Bazel loading graph. CI tool versions come
from `mise.toml`/`mise.lock` through `.github/actions/mise`, the only place that
pins the mise version (`mise run ci:units` rejects another one); jobs that use
`mise run` set `MISE_TASK_RUN_AUTO_INSTALL=false`.

## Publication audit

`node platform/quality/audit_repository.mjs` checks local Markdown links,
private paths and the `SECURITY.md` private-data registry; the heuristic does
not replace a manual audit. The only public exceptions are the exact domain
`proflyder.dev` and the namespace `dev.proflyder.home` (`dev/proflyder/home`)
as whole tokens; `audit_repository.test.mjs` pins the boundaries. There are no
global Gitleaks exceptions.

## Code without comments

No code in any language has comments: no line, block or doc comments (`//`,
`/* */`, `///`, `//!`, KDoc, `#`, docstrings, `<!-- -->`, `--`). Explanations go
only in Markdown: the module README ("Code notes"), `docs/`, `AGENTS.md`. Code
that needs an explanation is rewritten with a better function or constant name.

The check is `platform/quality/no_comments.mjs` (`mise run lint:comments`;
`--staged`, `--fix`, `--stats`). It runs in `.githooks/pre-commit` (staged),
`.githooks/pre-push` (whole repository) and the `No comments in code` step of
`_quality.yml`, which feeds `ci-ok`.

The scanner uses per-language lexers, not regexes: `#` and `//` inside strings,
URLs, Rust raw strings, Kotlin/JS templates, JS regexes, heredocs and
`$#`/`${x#y}` are not comments. Scripts in YAML `run:`/`script:` blocks are
checked as code in their language; files without an extension go by shebang.
Markdown and `.txt` are not checked.

Exclusions (`EXCLUDED`): `testdata/`, `fixtures/`, `tests/golden/`,
`third_party/`, `vendor/`, `generated/`, `resources/`, `artifacts/`, the vendored
TensorFlow microfrontend and kissfft, `gradlew`/`gradlew.bat`, `*.lock`,
`*.patch`.

Allowlist (`ALLOWED`), only directives a tool needs: shebang `#!` on the first
line; `#MISE`/`#USAGE` in `mise-tasks/`; `# shellcheck disable|source|shell=`;
Dockerfile parser directives (`# syntax=`, `# escape=`, `# check=`) on the first
line; `#cloud-config`; `#Requires` in PowerShell; a one-line `// SAFETY: ...` in
Rust (required by `clippy::undocumented_unsafe_blocks`). Because of that the
workspace sets `clippy::missing_safety_doc = "allow"` and the contract of an
unsafe function goes in the crate README. A new exception needs a reason here
and a test in `no_comments.test.mjs`.

GitHub Actions are pinned by SHA (a comment after the SHA is forbidden). When
updating, change the SHA in the workflow and the row here:

| Action | Version | SHA |
| --- | --- | --- |
| actions/attest-build-provenance | v4.2.2 | 4d101475d8b20a2381f78447822ac1eab6504dd8 |
| actions/cache (restore, save) | v6.1.0 | 55cc8345863c7cc4c66a329aec7e433d2d1c52a9 |
| actions/checkout | v7.0.1 | 3d3c42e5aac5ba805825da76410c181273ba90b1 |
| actions/download-artifact | v8.0.2 | 9000827ccba6bdab643e8b6fd33ac0654aef8333 |
| actions/github-script | v9.0.0 | 3a2844b7e9c422d3c10d287c895573f7108da1b3 |
| actions/setup-java | v6.2.0 | 77dd5b2ce225ea11469928ac317850245a74ae78 |
| actions/upload-artifact | v7.0.2 | cf430e030ddbb5b0abf93d22962f4752f3646cd9 |
| android-actions/setup-android | v4.0.4 | be39fa834029ff78f1a44aa3bb0819b8fc2bd8fd |
| bazel-contrib/setup-bazel | v0.19.1 | 104e3eea9447cdaa4b00d0fb46191a3985d26ab3 |
| docker/login-action | v4.8.0 | 8aa5831fb8d48d8f76594c7ddde61ae58019f550 |
| hashicorp/vault-action | v4.0.0 | 892a26828f195e65540a40b4768ae4571f51ebfc |
| jdx/mise-action | v5.2.7 | b44d12e7d0d8ee7461bb893e1b1993500433185b |
| mlugg/setup-zig | v2.2.1 | d1434d08867e3ee9daa34448df10607b98908d29 |
