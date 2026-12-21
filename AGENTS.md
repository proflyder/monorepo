# Working in yandex-station-lab

## Docs first, clean up last

- Before answering or acting on infrastructure, devices, services or processes,
  read the repository docs: `docs/README.md` (index), `docs/STATE.md`,
  `docs/NETWORK.md`, `docs/ARCHITECTURE.md`, the relevant README and
  `docs/SECRETS.md` for access. Do not guess the inventory (hosts, Proxmox
  VMs/CTs, addresses, versions) and do not ask the owner for what is written
  down.
- When the task is done, clean up: remove stale worktrees and their branches
  (only `^bb/` and your own temporary ones), stopped or extra Docker containers,
  images and volumes created for the task, the Bazel output base and caches of
  finished worktrees (`bazel clean --expunge` or delete the output base),
  temporary files in `/tmp` and `$BB_THREAD_STORAGE`, test bb threads and
  finished worker threads. Never touch `local-history`, backups
  (`local-data/local/backups`) or other sessions' data. The report lists what
  was removed and how much space was freed.

## Documentation rules

- Docs are written in English. The only Russian allowed is functional text the
  product needs at runtime (UI strings, voice grammar, assistant prompts, TTS
  text, Russian test fixtures, the wake word); a doc that quotes it explains it
  in English.
- Docs hold only what code cannot: why a design was chosen and what was
  rejected, invariants and contracts between components, where things live and
  what links to what, runbooks, hardware and protocol facts, known traps, open
  work, decision records. No file-by-file walkthroughs, no field lists that
  mirror structs or configs, no usage that `--help` prints, no history
  narratives.
- One canonical place per fact; link to it instead of copying. Load the
  human-writing skill (`.claude/skills/human-writing/SKILL.md`) before writing.

## Code without comments

- No agent writes code comments in any language: `//`, `/* */`, `///`, `//!`,
  KDoc/JSDoc, `#`, docstrings, `<!-- -->`, `--`. Code that needs an
  explanation is rewritten (function or constant name).
- Explanations, invariants, reasons, protocols and warnings go only in
  Markdown: the module README ("Code notes"), `docs/DECISIONS.md`,
  `docs/ARCHITECTURE.md`, RICARDO.md and similar.
- The check is `platform/quality/no_comments.mjs` (`mise run lint:comments`):
  pre-commit/pre-push hooks and a step in `_quality.yml` inside `ci-ok`. Only
  machine directives from the allowlist are allowed (shebang, `#MISE`,
  `# shellcheck`, parser directives, a one-line `// SAFETY:` for
  `clippy::undocumented_unsafe_blocks`); list and exclusions in
  `docs/TESTING.md` ("Code without comments"). Extend the allowlist only when a
  tool does not work without the directive.

## Agent orchestration and model policy

- The primary Codex thread owns planning, architecture, task decomposition,
  coordination, review, and acceptance. Delegate research, implementation, and
  test execution exclusively to BB child threads via `bb thread spawn --parent-self`.
  This also applies when the user asks for Codex workers. Never use in-process
  subagents or another delegation mechanism outside BB.
- Only the primary thread delegates. A worker thread (`bb status` shows a
  parent thread) never runs `bb thread spawn` and never hands its task to
  another thread or model: it does the assigned work itself, whatever its
  provider (Claude Code, Codex, opencode). If the task is too large, it reports
  that to the parent instead of splitting it.
- When the user requests Codex workers, use provider `codex` with the primary
  Codex thread's model and `--reasoning-level low` unless otherwise specified.
  The `mode` options below apply only to `acp-opencode`.
- Default worker provider is `acp-opencode` and model is `opencode-go/deepseek-v4.1-flash` with
  `--reasoning-level low`. Research workers use `mode=plan`; implementation
  workers use `mode=build`. Prefer Flash throughout; raise the reasoning level
  or switch model only with explicit user approval.
- Never launch `opencode-go/deepseek-v4-pro`, any other Pro model, or a fallback
  model without explicit user approval for that specific escalation. First explain
  why Flash is insufficient and which bounded task needs Pro. A timeout, failure,
  or quota limit does not authorize escalation.
- Every worker assignment specifies objective, relevant context and paths,
  permitted edit scope, constraints, acceptance criteria, validation commands,
  and the expected report: findings, changed files, checks/results, blockers.
- Worker threads must read the applicable `AGENTS.md` files and current sources,
  preserve other sessions' changes, and obey the existing local Git, privacy,
  Pulsar, and device-operation rules.
- Use `bb thread spawn` with `--parent-self`, `--reasoning-level low`, and
  explicit project, environment, provider, and model. Reuse the existing
  environment for sequential shared-checkout tasks; use separate worktrees only
  when appropriate. Ignored files (secrets, local tools, build outputs) are not
  copied into worktrees.
- Start with one write worker per shared checkout. Parallel research is allowed;
  concurrent writers require nonoverlapping file ownership or deliberate
  isolation.
- The primary agent inspects actual diffs and validation evidence before
  accepting changes. Worker self-reports alone are insufficient. The primary owns
  final local commits; workers do not commit unless explicitly assigned.
- If delegation is unavailable, report the blocker; do not silently switch models
  or take over implementation. The primary may directly edit orchestration
  instructions and perform review/integration checks.

## CI: one trigger per workflow

- Every `.github/workflows/*.yml` has exactly one event in `on:`
  (`workflow_dispatch`, `workflow_call`, `pull_request`, `push` or `schedule`).
  Two events mean two thin wrapper files calling one reusable `_*.yml`
  (`on: workflow_call`); shared steps are a composite action in
  `.github/actions/<name>/`.
- All logic lives in reusables (`_ci.yml`, `_deploy-home.yml`, `_android.yml`,
  `_android-release.yml`, `_cleanup.yml`, `_unit.yml`, `_native.yml`, ...). A
  reusable never branches on `github.event_name` (the caller's event); the
  caller passes explicit inputs: `mode`, `dry_run`, `publish`, `distribution`,
  `save_cache`.
- Names that external contracts depend on never change: the required check
  `ci-ok` (branch protection and `platform/ci/safe-merge.mjs`) and the file
  `deploy-home.yml` (the post-merge deploy is awaited by it). So `ci-ok` stays a
  job in `ci.yml` and `_ci.yml` hands it an `ok`/`failing` aggregate.
- One source of truth for the Android release: build in `_android.yml`, signing
  and Firebase in `_android-release.yml`; PR CI (`_ci.yml`) and the manual
  `android-release.yml` call them.
- `platform/ci/check_units.mjs` enforces the rule (`workflowTriggerProblems`,
  `mise run ci:units`): more than one event, a `_*.yml` without
  `workflow_call`, or a reusable without `_` turns CI red.
- The caller job must grant the permissions its reusable requests. Its
  effective permissions are job-level `permissions`, else workflow-level, else
  none; the reusable's required permissions are the union of job-level and
  workflow-level `permissions` of all its jobs and nested
  `uses: ./.github/workflows/_*.yml`, recursively. Levels are
  `none < read < write`; if the caller grants less, GitHub fails with
  `startup_failure` before the run (incident #338/#339), so
  `workflowCallerPermissionProblems` (`mise run ci:units`) turns it red.
  `actionlint` does not catch this.
- Pattern and the trigger/wrapper/reusable table: `docs/TESTING.md` (CI).

## Home platform architecture

- Build the scheduler as a reusable task scheduling and delivery service.
  Alarms, reminders, and timers are domain conveniences over durable scheduling
  and queues. Keep HA, assistant, audio, and mobile concerns out of the core.
- Start with SQLite-backed durable queues and explicit leases/acknowledgements.
  Introduce an external broker only for a demonstrated deployment requirement;
  preserve the versioned protobuf API and idempotency semantics.
- The home server owns execution. Android manages server state; phone reminder
  notifications are an optional delivery channel, not the scheduling authority.
- Android lives in `projects/mobile/android`: Kotlin, root Bazel/Bazelisk,
  Metro compiler-plugin DI, Android Views, one Activity, and Fragment-based
  navigation behind typed contracts. Preserve feature API/implementation
  boundaries, clean architecture, and reusable Kotlin/navigation utilities.
- The approved public application ID is `dev.proflyder.home`, derived from the
  user's public domain `proflyder.dev`. Endpoints are configurable LAN
  addresses or private HTTPS names under the home suffix. Remote access goes
  through the self-hosted VPN (ocserv, external Cisco Secure Client/OpenConnect
  app); use system routing and verified TLS, without embedding a VPN client.
- HA integrates through an executor adapter. Assistants and future projects should
  share one extensible MCP gateway with domain tool groups, rather than one MCP
  server per project. Start MCP only when an actual client needs it.
- The scheduler owns live schedules and `ha-bridge` is their only executor;
  never enable a second executor for the same live schedules implicitly.

## Git and pull requests

The repository is published on GitHub (`origin`). `develop` changes only
through a squash-merged PR with a green `ci-ok`; a merge into `develop` deploys
the affected units at home. Details: `docs/GIT.md`.

- Every change is a `<type>/<name>` branch from a fresh `origin/develop` (or a
  separate `git worktree`), with clear commit messages after checking the diff
  and running suitable checks.
- Push a work branch and open a PR only when the user asks or within an agreed
  flow; direct push to `develop` is forbidden. Do not add remotes.
- Merge into `develop` only with `mise run pr:merge <N>`: the script merges a
  fresh `develop` into the branch and waits for `ci-ok` on the final head; a
  manual `gh pr merge` on a moved base gives an unchecked CI tree.
- Never rewrite history or revert others' changes; several chats may work in
  the project at once. Read current files before editing; keep others'
  uncommitted changes.
- Keep changes and documentation inside this project.

## Nested upstream repositories

`resources/` holds independent checkouts of third-party projects. Keep their
`.git`, history, staged/unstaged changes and remotes; never turn them into
submodules or gitlinks in the root repository. An existing upstream remote is
not permission to publish our changes.

The active Pulsar is first-party code in `projects/station/pulsar/` (AGPL-3.0;
`LICENSE`, README, docs and RICARDO.md kept). Upstream `Morvex885/pulsar` comes
in by hand as a patch:

```bash
git -C <upstream-checkout> diff vOLD..vNEW > /tmp/pulsar-upstream.patch
git apply -3 --directory=projects/station/pulsar /tmp/pulsar-upstream.patch
```

then a normal squash PR. Any merged change to `projects/station/pulsar/**` is a
Pulsar release: CI computes the version (`VERSION` holds only major.minor, the
patch is the unit's commit count, `platform/ci/version.mjs`, decision 60). PR CI
builds both architectures without publishing; the merge into `develop` builds
them again and publishes the `<version>` and `:latest` tags with provenance,
then `station-updater` in K3s installs the release on the speaker through HA.
GitHub Releases and tags in the monorepo are forbidden. Procedures:
`docs/OPERATIONS.md` and `projects/station/pulsar/RICARDO.md`. Pulsar's own
rules: `projects/station/pulsar/AGENTS.md`.

## Monorepo and Bazel

- Horizontal layout: `solutions/` are reusable solutions, `packages/` shared
  code and contracts, `projects/` compositions and deployment.
  `projects/home-assistant/` is the HA runtime, `projects/station/` the
  station and Pulsar, `resources/` only external checkouts.
- The root build contract is `MODULE.bazel` plus Bazelisk. Never add
  `WORKSPACE` or duplicate toolchain settings per app.
- First-party Rust builds with `rules_rust`. All Rust is one root Cargo
  workspace (`/Cargo.toml`, `/Cargo.lock`, `/rust-toolchain.toml`,
  `@crates//`), including `projects/station/ble-gateway` (`zbus`/`tokio`,
  armhf through `//platform/bazel/zig:armhf_linux`) and the Windows logon
  provider; shared code with several consumers goes to `packages/rust/`. There
  is no Go.
- After adding a Rust dependency update `Cargo.toml`/`Cargo.lock` and
  `crate-universe.lock` (`CARGO_BAZEL_REPIN=1 bazel build ...`), then run
  `bazel build` and `bazel test`.
- Never commit the Bazel output base, `bazel-*` symlinks or heavy caches;
  commit `MODULE.bazel.lock`.
- A solution never imports a project or holds a project-specific endpoint or DB
  path. The same solution runs in different projects.
- Architecture boundaries and language choice: `docs/MONOREPO.md`.

## GitOps under Flux

- Infrastructure handed to Flux (`projects/home/kubernetes/flux/`): the platform
  (`platform`: ESO, cert-manager, Traefik, shared routes), observability,
  Vaultwarden and Nexus. It changes only through Git and a merge into
  `develop`. Never `kubectl apply` these objects by hand; Flux restores Git
  state. OpenBao, the host firewall (nftables) and Cloudflare DNS stay manual.
- Bootstrap, secrets and status: `projects/home/kubernetes/flux/README.md`; the
  deploy key and settings live in OpenBao (`secret/k8s/flux-system/*`), not in
  Git. Flux applies app services from pins; CI has no inbound access to K3s.

## Feature compatibility

Develop Pulsar on top of the current shared state of all sessions. Never restore
an old build or old sources over a fresh fix. Keep the on-device wake word,
pre-roll, the ALSA ABI shim, mute, HA/MA, duck/resume and forwarding wake
commands to HA. The current version is in `docs/STATE.md`.

## Secrets: OpenBao only

- The only secret source is OpenBao (`secret/k8s/*` for ESO, `secret/ci/*` for
  CI, `secret/infra/*` for owner access). Locally there are only
  `secrets/openbao/operator.token` (policy `operator-kv`: read/write
  `secret/{ci,k8s,infra}/*`, no delete), `secrets/openbao/addr` and the SSH
  keys in `~/.ssh/home-lab/` (aliases
  `ssh -F ~/.ssh/home-lab/config pve|k3s|haos`). Path map: `docs/SECRETS.md`
  and `platform/workstation/catalog.json`; workstation: `docs/WORKSTATION.md`.
- When you need access or credentials (SSH to a host, a token, a password, an
  address), go to the catalogue, not key guessing or the owner:
  `docs/SECRETS.md` ("Host access"), then `secrets/NETWORK.md` (addresses,
  users), then `~/.ssh/home-lab/` (keys after `mise run secrets:pull`), then
  OpenBao `secret/infra/*` with `operator.token`. Ask the owner only if the
  catalogue lacks it, and add the gap to the catalogue.
- Tools come only from `mise.toml` (`mise install`); never download binaries by
  hand or put them in `local-data/`.
- Run deploy and maintenance scripts only through `mise run admin:*`
  (`mise tasks | grep admin:`): fnox passes secrets per the script's profile
  (`fnox.toml`, OpenBao references only) in temporary files deleted after the
  command; the K3s API tunnel opens by itself. A new script with secrets gets a
  profile in `fnox.toml` and an `admin:*` task. A one-off command:
  `mise run secrets:exec -- -P <profile> exec -- <cmd>`. Manual file fallback:
  `mise run secrets:file`/`secrets:clean`. Never print values or copy them to
  other files, logs or chat. `mise run doctor` shows what is missing;
  `secrets:login` (password plus TOTP) is for humans only.
- K3s cluster: only `mise run kubectl -- <args>` and `mise run helm -- <args>`
  (profile `kube`: admin kubeconfig from OpenBao plus an SSH tunnel to the API).
  Bare `kubectl`/`helm` on the workstation points at other clusters (the
  default context is not the home one); do not use it and do not change
  `~/.kube/config`. Logs and `exec` go the same way, e.g.
  `mise run kubectl -- -n nexus logs nexus-0 -c nexus`.
- Writes: GET, merge, POST with `options.cas`. A new path goes straight to
  OpenBao plus an entry in `platform/workstation/catalog.json` and
  `docs/SECRETS.md` (`mise run secrets:check` must be clean); no local copies.
- OpenBao admin (policies, auth) only at a human's request; recovery keys and
  the seal key are no longer on disk (the owner keeps copies in Bitwarden).
- After OpenBao changes the owner updates the Vaultwarden copy with
  `mise run vault:sync` (needs `BW_SESSION`).

## Documentation and private data

- `docs/STATE.md` holds current facts; `OPERATIONS.md` current commands;
  `PENDING.md` only open work; `DECISIONS.md` decisions in force. History stays
  in Git. Do not keep finished migration plans, one-off research, audits or
  generated reports in the source tree.
- Never commit secrets, env files with keys, voice recordings, logs, dumps,
  heavy backups or build binaries. Exceptions are in `.gitignore`.
- `artifacts/wakeword/ricardo-v1/` versions the compact model and its metadata;
  station builds stay on disk outside Git.
- Never print secret values in chat or diagnostic reports.
- Git is not a backup: keep ignored recovery data separately and never delete it
  for a clean git status.

## Station checks and changes

Pick checks by change. Docs and Git settings need no speaker restart or full
live test. For code use the tests next to it and the relevant checks. Never
change the device, music, volume or alarm only for Git maintenance.

## Publishing and protection

- Publish only `<type>/<name>` work branches; `develop` updates by PR merge.
  Never push archive refs or tags.
- Local `core.hooksPath=.githooks` enables pre-push: only the current work
  branch to the same name, no deletion; a clean tree, Gitleaks on outgoing
  commits and the audit.
- Never bypass the hook with `--no-verify`, another hooksPath or a mirror push.
- Public docs and examples use anonymised paths and names and TEST-NET
  `192.0.2.0/24`. Original deployment configs live only in `secrets/`.
- After edits run `node platform/quality/audit_repository.mjs` and Gitleaks. Do
  not add broad scanner exceptions; review every exception.

## Test placement

- Unit and component tests live next to the code under test.
- E2E lives in `projects/<project>/e2e/`, run by a project script.
- No root tests directory. Shared repository checks and orchestration live in
  `platform/quality/`; run rules in `docs/TESTING.md`.
