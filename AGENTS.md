# Working in yandex-station-lab

Home lab monorepo: a smart speaker running first-party Pulsar, a K3s home
server, Home Assistant, an Android app and shared Rust/Kotlin packages. Skills
in `.claude/skills/` are listed at session start; load the matching one before
acting. How this setup is organised and grown: `docs/AGENT-SETUP.md`.

## Layout

| Path | What |
|---|---|
| `solutions/` | reusable solutions; never import a project or hold its endpoints or DB paths |
| `packages/` | shared code and contracts (`packages/rust/` for Rust with several consumers) |
| `projects/` | compositions and deployment: `home/` (K3s, Flux), `home-assistant/`, `station/` (Pulsar, BLE gateway), `mobile/android/` |
| `platform/` | CI (`ci/`), quality gates (`quality/`), mise tasks, Bazel, workstation, agent hooks (`agents/`) |
| `resources/` | independent third-party checkouts only |
| `docs/` | `README.md` index, `STATE.md` facts, `OPERATIONS.md` commands, `PENDING.md` open work, `DECISIONS.md` decisions |

Boundaries and language choice: `docs/MONOREPO.md`.

## Finding code

When the question is how, where or why something works and the files are not
known yet, the first search is `code-index`, not `rg`, even if you can guess a
word the code uses:

```bash
code-index context "claim expired lease" "retry backoff attempts exhausted"
code-index show claim_due store.rs:Lease src/api.rs:40-90
```

`context` takes one to four queries of 3 to 8 English words, each for a
different part of the question, and prints whole functions with their users.
Fetch what is still missing with one `show`. This is enough to start; the
`code-search` skill only adds details. Use `rg` for an exact string or name you
were given and to list every occurrence, and when the program is missing or
exits with code 3. Never register projects yourself.

## How much process a task needs

| Task | Process |
|---|---|
| Question about infra, devices or services | read `docs/README.md`, `STATE.md`, `NETWORK.md`, `ARCHITECTURE.md`, the relevant README and `SECRETS.md` first; never guess inventory or ask the owner for what is written down |
| Docs or Git settings | branch, edit, `mise run audit`, PR; no device restart or live test |
| Code change | branch from fresh `origin/develop`, tests next to the code, relevant checks, PR, `ci-ok` |
| Pulsar, deploy, device | the above plus the station skill and docs; never touch music, volume or alarms for maintenance |
| Large or parallel work | primary plans and reviews, workers implement (`spawn-worker` skill) |
| Finished task | clean up (section below) and report what was removed and the space freed |

## Rules and their enforcers

"Advisory" means nothing checks it; follow it anyway, and see
`docs/AGENT-SETUP.md` before turning one into a check or hook.

### Code and docs

| Rule | Enforced by |
|---|---|
| No code comments in any language; explanations go to Markdown (module README "Code notes", `DECISIONS.md`, `ARCHITECTURE.md`, RICARDO.md). Only allowlisted machine directives (`docs/TESTING.md`, "Code without comments"); extend the allowlist only when a tool needs the directive | `mise run lint:comments`, pre-commit/pre-push, `_quality.yml` |
| Docs in English; Russian only as runtime text (UI, voice grammar, prompts, TTS, fixtures, wake word), explained in English | `mise run lint:cyrillic` + allowlist |
| Docs hold only what code cannot: why, invariants, contracts, where things live, runbooks, hardware facts, traps, open work, decisions. No file walkthroughs, struct mirrors, `--help` copies or history | advisory |
| One canonical place per fact; link instead of copying. Load `human-writing` before writing | advisory |
| `STATE.md` current facts, `OPERATIONS.md` commands, `PENDING.md` open work only, `DECISIONS.md` decisions in force; `AUDIT.md` open audit findings, closed in the PR that fixes them; no finished plans, one-off research, audits or reports in the tree | advisory |
| `artifacts/wakeword/ricardo-v1/` versions the compact model and metadata; station builds stay on disk outside Git | `.gitignore` |
| Unit/component tests next to the code; E2E in `projects/<project>/e2e/`; no root tests dir; shared checks in `platform/quality/` | `mise run ci:units` (every file routed) |
| Skills: name + description (<=450 chars, "Use when/before"), links resolve; `CLAUDE.md` is only `@AGENTS.md`; this file under 200 lines | `mise run lint:agents`, `_quality.yml` |
| No assistant names in identifiers; use role-based names | advisory |

### Git, PRs, CI

| Rule | Enforced by |
|---|---|
| `develop` changes only by squash-merged PR with green `ci-ok`; a merge deploys affected units | branch protection |
| Work on `<type>/<name>` from fresh `origin/develop` or a separate worktree; check the diff and run checks before committing | advisory |
| Push and open PRs only when asked or in an agreed flow; never push `develop`, archive refs or tags; no new remotes | pre-push hook (`core.hooksPath=.githooks`), protection |
| Merge only with `mise run pr:merge <N>` (merges fresh `develop`, waits for `ci-ok` on the final head) | advisory; see `merge` skill, `docs/GIT.md` |
| Never rewrite history, revert others' work or drop their uncommitted changes; several chats share the repo | advisory |
| Commits only as `<owner login> <owner-id+owner@users.noreply.github.com>`; no `Co-authored-by` or AI attribution in commits, PR title or body | `commit-msg`, pre-push, quality job, `safe-merge.mjs` |
| Never bypass hooks (`--no-verify`, other hooksPath, mirror push) | advisory |
| Every workflow has exactly one `on:` event; logic in `_*.yml` reusables with `workflow_call` that never branch on `github.event_name`; shared steps in `.github/actions/<name>/` | `workflowTriggerProblems` (`mise run ci:units`) |
| A caller job grants at least the permissions its reusable needs (else `startup_failure`) | `workflowCallerPermissionProblems` |
| Names `ci-ok` and `deploy-home.yml` never change; Android release built only in `_android.yml` + `_android-release.yml` | `safe-merge.mjs`, protection; advisory |
| CI details and the trigger table | `docs/TESTING.md` (CI) |

### Secrets and private data

| Rule | Enforced by |
|---|---|
| OpenBao is the only secret source (`secret/k8s/*` ESO, `secret/ci/*` CI, `secret/infra/*` owner access). Locally only `secrets/openbao/{operator.token,addr}` and `~/.ssh/home-lab/` | `mise run secrets:check`, Gitleaks |
| Need access? Catalogue first: `docs/SECRETS.md` "Host access", `secrets/NETWORK.md`, `~/.ssh/home-lab/` (after `mise run secrets:pull`), then OpenBao `secret/infra/*`; ask the owner only if missing and add the gap. A value only the owner has: T3 tool `request_secret` with `delivery: file`, never in chat | advisory |
| Scripts with secrets only through `mise run admin:*` (fnox profiles in `fnox.toml`); one-offs `mise run secrets:exec -- -P <profile> exec -- <cmd>`; new scripts get a profile and a task | advisory |
| `mise run doctor` shows what is missing; manual file fallback `mise run secrets:file` / `secrets:clean`; `secrets:login` (password + TOTP) is for humans only; recovery and seal keys are not on disk | advisory |
| K3s only via `mise run kubectl` / `mise run helm`; never bare `kubectl`/`helm` or edit `~/.kube/config` | advisory |
| KV writes: GET, merge, POST with `options.cas`; new paths go to OpenBao plus `platform/workstation/catalog.json` and `docs/SECRETS.md`; no local copies | `mise run secrets:check` |
| OpenBao admin (policies, auth) only on a human's request; the owner runs `mise run vault:sync` after changes | advisory |
| Never print, log or copy secret values | Gitleaks (outgoing), advisory |
| Never commit secrets, key env files, voice recordings, logs, dumps, heavy backups, build binaries | `.gitignore`, Gitleaks, `mise run audit` |
| Public docs use anonymised names and TEST-NET `192.0.2.0/24`; real configs only in `secrets/` | `mise run audit` |
| After edits run `node platform/quality/audit_repository.mjs` and Gitleaks; no broad scanner exceptions, review each one | CI quality job |
| Tools only from `mise.toml`; no hand-downloaded binaries or binaries in `local-data/` | advisory |
| Git is not a backup; never delete ignored recovery data for a clean status | advisory |

### Infrastructure

| Rule | Enforced by |
|---|---|
| Flux-managed objects (`projects/home/kubernetes/flux/`: platform, observability, Vaultwarden, Nexus) change only through Git; never `kubectl apply` them. OpenBao, nftables, Cloudflare DNS stay manual | Flux reconcile |
| Flux deploy key and settings live in OpenBao `secret/k8s/flux-system/*`; CI has no inbound access to K3s | advisory |
| The scheduler owns live schedules and `ha-bridge` is their only executor; never enable a second executor implicitly | advisory |
| Never change the device, music, volume or alarms only for Git maintenance | advisory |

### Build

| Rule | Enforced by |
|---|---|
| Root build is `MODULE.bazel` + Bazelisk; no `WORKSPACE`, no per-app toolchains | review |
| All Rust is one root Cargo workspace built with `rules_rust` (armhf via `//platform/bazel/zig:armhf_linux`); no Go | `bazel build`/`test` in CI |
| New Rust dep: update `Cargo.toml`, `Cargo.lock`, `crate-universe.lock` (`CARGO_BAZEL_REPIN=1 bazel build ...`), then build and test | CI |
| Commit `MODULE.bazel.lock`; never the output base, `bazel-*` symlinks or caches | `.gitignore` |

### Pulsar and upstream checkouts

| Rule | Enforced by |
|---|---|
| `resources/` checkouts keep their `.git`, history, changes and remotes; never submodules or gitlinks; an upstream remote is not permission to publish | `mise run audit` (gitlinks) |
| Pulsar is first-party in `projects/station/pulsar/` (AGPL-3.0, keep `LICENSE`, README, docs, RICARDO.md); upstream comes in by patch (`git diff vOLD..vNEW`, `git apply -3 --directory=projects/station/pulsar`), then a normal PR. Own rules: `projects/station/pulsar/AGENTS.md` | advisory |
| Any merged Pulsar change is a release: CI computes the version (`VERSION` holds major.minor only, decision 60); no GitHub Releases or tags | `platform/ci/version.mjs`, pre-push |
| Develop on the current shared state; never restore old builds or sources over a fix. Keep wake word, pre-roll, ALSA ABI shim, mute, HA/MA, duck/resume, forwarding wake commands to HA | advisory |
| Release and rollback procedure | `station-deploy` skill, `docs/OPERATIONS.md` |

### Home platform design

Advisory, design decisions in force (`docs/ARCHITECTURE.md`, `docs/DECISIONS.md`):

- The scheduler is a reusable task scheduling and delivery service; alarms,
  reminders and timers sit on top. HA, assistant, audio and mobile stay out of
  the core. SQLite-backed durable queues with explicit leases and acks; an
  external broker only for a demonstrated need; keep the versioned protobuf API
  and idempotency.
- The home server owns execution. Android manages server state; phone
  notifications are an optional channel, not the scheduling authority.
- Android in `projects/mobile/android`: Kotlin, root Bazel, Metro DI, Views,
  one Activity, Fragment navigation behind typed contracts, feature API/impl
  boundaries. Application ID `dev.proflyder.home`. Endpoints are configurable
  LAN addresses or private HTTPS names; remote access only through the
  self-hosted VPN with system routing and verified TLS, no embedded VPN client.
- HA integrates through an executor adapter. One extensible MCP gateway with
  domain tool groups, started only when a real client needs it.

## Agents and workers

| Rule | Enforced by |
|---|---|
| The primary thread plans, decomposes, reviews and accepts; research, implementation and test runs go to T3 Code child threads (`delegate_task`), never in-process subagents | advisory; `spawn-worker` skill |
| A worker never spawns or hands off; too large means report to the parent | advisory |
| Default worker: `claudeAgent`, `claude-opus-5-6`, effort `low`. Any other model needs explicit approval; a timeout or quota is not approval | advisory |
| One write worker per shared checkout; concurrent writers need disjoint files or isolation | advisory |
| The primary inspects real diffs and evidence, owns commits; if delegation is unavailable, report it, do not silently take over | advisory |
| Full policy and assignment template | `docs/AGENT-SETUP.md` (Workers) |

## Clean up when done

Remove stale worktrees and their branches (only `^t3/` of finished threads and
your own), stopped or extra Docker containers, images and volumes made for the
task, the Bazel output base of finished worktrees (`bazel clean --expunge`),
`target/`, temp files in `/tmp`, test threads and finished workers.
Never touch `local-history`, `local-data/local/backups` or other
sessions' data. Keep changes and docs inside this project.
