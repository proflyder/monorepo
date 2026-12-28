# Decisions

Format: decision, why, consequences. Numbers are stable because code and CI
refer to them (`DECISIONS 36`, `54`, `55`, `60` and others); never renumber.
Facts: `STATE.md`; recovery: `REBUILD.md`; secrets: `SECRETS.md`. When a
decision changes, update this file and `STATE.md`.

1. **Pulsar instead of the stock assistant.** Full control, local STT/TTS, HA
   Assist, egress quarantine. `maind` is stopped; no hybrid mode.
2. **Proxmox with a HAOS VM and an Ubuntu/K3s VM.** HAOS keeps
   Supervisor/add-ons; K3s runs voice, assistants and observability; they
   update independently.
3. **Wi-Fi 4-address/WDS uplink with Ethernet fallback.** `vmbr0` keeps L2, so
   VM IPs and URLs do not change and no NAT or PCI passthrough is needed. Never
   both uplinks in the bridge.
4. **Own VPN and private HTTPS names, no public HA.** Only `443/tcp+udp` to
   ocserv (certificate or password plus TOTP) is exposed. Services sit behind
   Traefik in K3s with a wildcard Let's Encrypt (DNS-01) under a private suffix
   and a LAN/VPN allow-list; DNS points to a LAN address.
5. **Local STT/TTS.** GigaAM primary, Whisper fallback, Piper; the assistant
   gets only free speech. The cloud sees text, never audio.
6. **The assistant owns no state.** Schedules belong to the scheduler (10),
   volume and music to HA; local intents work without the LLM.
7. **MA plus Spotify Connect.** MA is the local hub, Connect serves the phone,
   Pulsar is a Sendspin player. One account is one stream slot.
8. **BLE gateway for emergency provisioning.** Works without Wi-Fi and cloud
   (GATT: SSID/PSK/token).
9. **OTA/ADB fortress and egress guard.** Protects against OTA, reset and ADB
   lockout; public WAN and Yandex are closed. A factory reset removes the
   protection.
10. **Schedules in the canonical scheduler, sound in HA.** `solutions/scheduler`
    owns alarms, timers and reminders; `ha-bridge` executes the `home` queue;
    voice and Android use the Connect API.
11. **Recovery is local plus offsite** (HA, K3s, PVE, station, SHA-256 checks).
    There is no Midi factory image; the OTA block does not replace recovery.
12. **Monorepo with Bazel.** Hermetic build, tests next to code. Languages:
    35 and 41.
13. **Home scenarios are HA scripts labelled `scenario`.** Only labelled scripts
    enter the catalogue; icons, rooms and names are display only.
14. **Reminder grammar has one `{text}` slot** before or after the date/time; two
    fragments around the date are deliberately not recognised.
15. **Station SSH uses a key, with the password as emergency fallback.** ADB and
    SSH are LAN-only.
16. **The scheduler, not HA helpers, is the source of truth for schedules.**
    Notes stay in `todo.notes`.
17. **K3s services are pinned by image digest.** Bazel `rules_oci` (distroless,
    base by digest), `ghcr.io/proflyder/<name>@sha256:…`,
    `imagePullPolicy: IfNotPresent`. Flux applies them (53 to 55).
18. **OpenBao is the only secret server.** Raft on a local Retain PV; audit to
    stdout and Loki so a full disk cannot block requests. Auto-unseal uses the
    built-in `static` seal with the key in a Secret on the same node, for
    unattended reboots; the owner accepted the risk, no external KMS/HSM/TPM.
    The key is not in snapshots and is stored offsite separately. Humans use
    `userpass` with TOTP and an `admin` policy without `sys/seal`/`raw`/`rekey`;
    CI uses GitHub OIDC only for Android (TTL at most 15 minutes); pods use
    Kubernetes auth (`secret/k8s/*`). The
    root token is revoked; recovery keys are offline.
19. **Git: PRs only, squash, `ci-ok`.** A merge runs `deploy-home` (build and
    publish versions) and Flux applies. Rollback is a revert of the PR, never
    `kubectl rollout undo`.
20. **Pulsar releases from the monorepo and ships through the HA updater.** Any
    merged change under `projects/station/pulsar/**` is a release: `deploy-home`
    builds it and publishes `ghcr.io/proflyder/pulsar-firmware:<version>` and
    `:latest` (60, 79); no GitHub Releases or tags. `station-updater` in K3s
    (77) installs it through HA `update.install` without approval and checks
    the version. Rollback happens on the station (`.prev` plus
    `ctl.sh reload`), not in CI. Station egress allows HTTPS only to GitHub
    ranges; other WAN is dropped.
21. **currency-bot is a Rust backend without its own bot; tokens in OpenBao.**
    SQLite; alerts go to the rates channel with the personal assistant's bot
    token, `sendMessage` only. The assistant long-polls the same bot, so
    `setWebhook`/`deleteWebhook`/`getUpdates` are forbidden in currency-bot (a
    test enforces it). Commands and rate questions go to the assistant through
    mcp-gateway `currency_*`; there is no inbound public path; the API is
    LAN/VPN. Flux deploys it by pins (54).
22. **One MCP gateway; restarts only with confirmation.** Infrastructure
    diagnostics go only through `solutions/mcp-gateway`; assistants have no SA
    token or kubectl. Groups: `infra.read`, `infra.fix` (the only mutation is a
    rollout restart from the catalogue, prepare then confirm, TTL 90 s, cooldown
    5 minutes) and `infra.report` (fixed recipient). Self-disrupting targets
    (`mcp-gateway`) are patched with a delay so the answer can be spoken first.
    HAOS, MA and the station are read-only. RBAC `patch` with `resourceNames`
    must match the catalogue (contract test). Reports go through the personal
    assistant's bot.
23. **External dead-man switch on a Cloudflare Worker (`solutions/heartbeat`).**
    Alertmanager sends `Watchdog` to the Worker; silence beyond the grace period
    goes to Telegram through the personal assistant's bot, with no third-party
    monitoring. One bot serves the assistant, the reports and the switch.
    Trade-off: a rotated or blocked bot stops all three, and its token is also in
    the Worker secrets, so rotate every copy (`OPERATIONS.md`, External
    heartbeat).
24. **Offsite backup on Google Drive with restic; keys elsewhere.** Drive has no
    card attached, so overspending is impossible; scope `drive.file`. R2 was
    rejected for lacking a hard spending cap. Encryption on the node, limits
    2 GiB per run and 5 GiB per repository. Only restorable data leaves (raft
    snapshot, SQLite, ledger, the encrypted HA backup); `secrets/`, CA, VPN keys
    and seal/recovery keys never do (the script refuses
    `*seal*`/`*recovery*`/`*.key`). The restic password is in a password manager
    outside the home.
25. **The voice profile is a manual mode.** The truth is
    `input_select.ricardo_voice_profile`, changed only explicitly (voice,
    dashboard, Android). Never inferred from the phrase or time, no automatic
    return; it affects only free speech. A read error is a refusal, not a guess.
26. **The personal assistant sees only the personal bb profile.** The gateway
    filters work and unknown projects so they look non-existent. Spawning an
    agent is prepare, confirmation, confirm (TTL 90 s).
27. **Work speech goes only to the work instance, fail-closed.** bb errors never
    fall back to the personal one.
28. **Home services reach bb only through the plugin and an SSH forced
    command.** The plugin's HTTP listens on loopback on CT 103 (token plus
    HMAC); `mcp-gateway` uses SSH with a restricted key, pinned `known_hosts` and
    a forced command. The route through bb Connect is closed.
29. **bb's built-in MCP is not used for voice:** it is all-or-nothing and cannot
    restrict projects or profile or return a short refusal. A thin plugin with
    an explicit contract replaces it.
30. **Own credential provider instead of Windows autologon.** The firmware
    cannot tell WoL from the power button, so HA authorises logon with a one-time
    grant issued before WoL. Without a grant the normal PIN logon applies.
    `solutions/windows-logon-provider`.
31. **A grant serves only its purpose: `logon` after a cold boot, `unlock` for a
    locked session of the same user.** The mode is a pure function of the
    scenario, the WTS session and uptime (Windows 11 calls `CPUS_LOGON` on lock
    too). The MAC covers the purpose, so one purpose cannot serve another; a
    request error is a refusal.
32. **`wakegrant` is its own service, not part of `mcp-gateway`.** Plain HTTP on
    the LAN with HMAC both ways over a server nonce, fail-closed; grants are
    one-time, 180 s, SQLite. Contract:
    `packages/contracts/wakegrant/PROTOCOL.md`.
33. **Superseded by 39.**
34. **Windows binaries are public OCI artifacts in GHCR through ORAS.** Install
    by digest after `sha256sum -c` and `gh attestation verify`. A version tag is
    immutable. GitHub Releases were rejected (they would mix monorepo
    products); Maven/NuGet need auth even to read. A new GHCR package may be
    created private; make it public once in the UI.
35. **Language follows where code runs.** K3s services and deploy tools are Rust
    (one Bazel to OCI pipeline). Host glue up to about 200 lines without
    protocols or crypto is shell or Python stdlib; anything bigger is a Rust
    binary by digest. CI glue is JS (`actions/github-script`, `platform/ci/`
    modules, `node --test`, no npm). Bazel build tools use the stack's language
    in the exec configuration (Android: Kotlin); the build never depends on the
    host `python3`. Python covers wake word ML, station dev tools, YAML checks
    and live e2e. Existing operator Python scripts are rewritten only together
    with a substantial redesign. No Go.
36. **Superseded by 79** (build and publish on merge).
37. **Pulsar is first-party code in the monorepo** (AGPL-3.0). Upstream comes in
    by hand as a patch (`AGENTS.md`); no automatic fork sync. The package name
    `proflyder/pulsar-firmware` is baked into `pulsar_update::UPDATE_REPO` of
    installed firmware; never rename it. Release: 20.
38. **The pod template carries a hash of the rendered unit, not the Git
    revision** (`proflyder.dev/rollout`, `BUILD_ID` masked). The revision
    restarted every pod on every merge. ESO Secrets are not part of the hash.
39. **The Windows provider is Rust on Bazel without Visual Studio.**
    `x86_64-pc-windows-gnu` with a hermetic zig `cc_toolchain`; `bindings.rs`
    is generated by `windows-bindgen` and committed. Two rules_rust patches
    (Bazel cannot tell gnu from msvc) need rechecking on updates. The PE
    timestamp is zeroed for immutable tags. Networking uses WinHTTP, not
    `reqwest`/`tokio`: a technical exception to 40 (the OS stack inside
    LogonUI). Logging is a custom `tracing` layer (LogonUI contract, no stderr).
40. **One Rust workspace and a shared core.** One `/Cargo.toml`, `/Cargo.lock`,
    `/rust-toolchain.toml`, `@crates//`; pins in `[workspace.dependencies]`,
    lints in `[workspace.lints]`. Code with two consumers goes to
    `packages/rust/` (no `projects/**`, no project endpoints). Standard crates
    (`tokio`, `tracing`, `thiserror`/`anyhow`, `clap`, `serde`, `axum`,
    `reqwest`+`rustls`, ...) over hand-written ones. Exceptions: WinHTTP in the
    logon provider, `libc`/`unsafe` in Pulsar DSP/FFI. The assistant's name is
    not used in identifiers; shared crates are `home-*`.
41. **Platform services are Rust over the shared core.** The motive is
    architecture, not resources: shared config/healthcheck/backoff/SQLite/
    clients, typed contracts, a pure domain without I/O. Solution layers:
    `domain`, `store`, `api`, `bin`; the wire schema is neither the domain model
    nor the DB schema. RPC is `connectrpc` + `buffa` (Connect JSON/binary and
    gRPC-Web on one listener; `tonic` cannot do Connect). The bearer goes
    through `connectrpc::Interceptor`, otherwise gRPC gets `Unknown` instead of
    `Unauthenticated`. Golden fixtures in `testdata/contract/` are the contract
    reference.
42. **Password manager: self-hosted Vaultwarden** (LAN/VPN): free, data at home.
    OpenBao stays the source of machine secrets and Vaultwarden gets a copy.
    Registration closed, egress DNS only.
43. **The mcp-gateway MCP contract is compared semantically** (objects as
    subsets, arrays exact, SSE framing byte for byte) because `rmcp` does not
    emit some fields of the previous SDK. Auth, health, `/metrics` and
    `/v1/voice/*` compare byte for byte. Implementation:
    `packages/rust/home-contracttest`.
44. **Workstation and CI come from `mise.toml`; secrets from OpenBao.** Versions
    and `mise.lock` are the single point; Bazel stays hermetic through
    `MODULE.bazel`. A new machine runs `mise run setup`. The path catalogue
    (names only) is in Git and checked by `mise run secrets:check`.
45. **Public TLS uses the system CA bundle through `home-tls`.** `reqwest` with
    `rustls-no-provider`: the firmware sets its own roots and Cargo unifies
    workspace features, so built-in roots cannot be enabled. An empty bundle is
    a startup error; public clients only use `home_tls::public_https_client()`.
46. **The scheduler stores scenario definitions; `ha-scenario` executes them.**
    One owner of schedules (10): time triggers are `schedules` rows in the
    `scenario` queue. The scheduler only validates. `GetStatus` reports storage
    presence and the deployment flag `SCENARIO_EXECUTION` instead of guessing
    from live pods.
47. **Household scenarios are native scheduler definitions, not HA scripts.**
    Voice calls `RunScenario` by exact label. The seed is idempotent and never
    overwrites existing definitions (owner edits survive).
48. **Secrets for local scripts come from fnox through `mise run admin:*`.**
    `fnox.toml` holds only OpenBao references; file secrets are temporary 0600
    files deleted after the command. `secrets:file` is the fallback. The offsite
    `rclone.conf` is not passed (rclone on the node refreshes OAuth itself).
48a. **Phone-to-speaker calls are WebRTC P2P with signalling in
    `solutions/intercom`.** The cluster carries no audio; the service keeps
    ephemeral state and relays SDP/ICE. Connect over HTTP/1.1 (unary plus
    server-streaming `Watch`) because bidi needs HTTP/2. Identity comes from the
    token, not the request. The contract is symmetric; TURN can be added through
    `GetIceConfig` config without client changes.
49. **Only `develop` writes Actions caches** (`warm-android`, `warm-rust` in
    `deploy-home`); PRs only restore. A PR cache is invisible to other PRs but
    eats the shared 10 GB limit. There is one Rust disk cache (`warm`): image
    publishing (`_unit-publish.yml`) only reads it; seven per-unit caches of
    about 1.8 GB used to evict the Android cache and Android PRs built from
    scratch. After saving, `warm-android` and `warm-rust` delete older entries
    of their family on `develop` (`platform/ci/cache_prune.mjs`, action
    `cache-prune`, `actions: write`), keeping the newest; the just-saved and
    newer entries (parallel deploys) stay. Families are separate, `bazel fetch`
    is not used (it pulls every toolchain), the disk cache is bounded by GC. The
    APK builds once without secrets (`google-services.json` is not secret);
    signing and Firebase happen only in `_android-release.yml` with the
    `Android` Environment, so fork PRs pass the main check.
50. **Android-only Bazel flags live in `platform/android/android.bazelrc` under
    `--config=android`.** The root `.bazelrc` is a global input of the CI
    planner (a change runs every unit). Without the config the build fails at
    analysis instead of silently producing an APK for another ABI.
51. **A unit's checks and images run in one job** (`_unit.yml`): no second build
    and no cold Bazel server. Attestation uses static steps per image index (the
    action takes one OCI subject). Python units without images are one job.
    Refined for PR CI by 81; publishing moved to a second job by 80.
52. **CI reads artifacts through the home Nexus.** Only `/repository/*` is
    exposed (through the Cloudflare Tunnel) with limits; UI/REST stay behind the
    allow-list. CI has a read role only. Without `NEXUS_HOST`/secret (forks) or
    with Nexus down the build goes direct.
53. **Sensitive infrastructure uses pull-based GitOps on Flux.** Bootstrap
    installs the source/kustomize/helm controllers with a read-only deploy key
    from OpenBao; Flux installs the image and notification controllers itself
    (76). CI has no admin access to the cluster. Cloudflare DNS is manual.
54. **Flux rolls every app deploy unit; CI only publishes versions.** Job
    `images` builds the affected images and publishes tag
    `1.0.<develop commit count>` (79); Flux image automation (76) writes the
    digest to `deploy/home-apps`, which Flux reads as
    `ConfigMap/home-app-images`. CI has no VPN, OpenBao or kubeconfig on this
    path. Executor modes are a Git patch, not a deploy side effect. Rollback is
    a revert in `develop`; reverting a pin is an emergency path and needs the
    image automation suspended first. PVCs carry
    `kustomize.toolkit.fluxcd.io/prune: disabled`.
55. **CI has no inbound access to K3s.** `deploy-home` applies nothing (jobs
    `plan`, `images`, `native`, `notify-flux`, `warm-*`; `station-updater` runs
    in the cluster). The VPN group `ci` and `443` remain only for Android OIDC.
    Emergency admin tools (`scheduler/deploy.sh`, `external-secrets/deploy.sh`)
    remain; the normal path is merge, publish, Flux.
56. **The wake word is trained from scratch only** (`--from-scratch`):
    fine-tuning lowered recall in every experiment, even with a small LR and
    frozen BatchNorm. Recipe: `WAKE-WORD.md`.
57. **Assistant config is the agent-host instance ConfigMap from Git.** The
    overlay `projects/home/kubernetes/agent-host/<instance>` (persona, prompts,
    skills, `agent.yaml`) is checked by the chart tests and `runner_tests`; no
    separate config image or drift sidecar.
58. **HA config is delivered by in-cluster pull sync
    (`solutions/ha-config-sync`), not CI over VPN.** CI has no permanent LAN
    path and a one-off job cannot fix drift. Apply means staging, backup,
    `check_config`, rollback on error; HA restarts only while no alarm rings.
    `configuration.yaml`, `secrets.yaml`, `scenes.yaml` are off limits.
59. **One trigger per workflow, logic in reusables.** Inside a reusable
    `github.event_name` is the caller's event, and branching on it picked wrong
    branches; callers pass explicit inputs. `ci-ok` stays a job in `ci.yml` and
    `deploy-home.yml` keeps its name (external contracts). Checked by
    `check_units.mjs`.
60. **Native unit versions are computed, not bumped.** `VERSION` holds
    `major.minor`; the patch is the commit count on the unit's paths in `HEAD^1`
    (`platform/ci/version.mjs`). The merge ref and the squash commit share the
    first parent, so the PR binary's version equals the release version, read
    from the `org.opencontainers.image.version` annotation. Any merged change to
    the unit is a release. `_native-release.yml` counts from the unit's last
    change (`--released`), so a rebuild keeps the published version. Only the unit's own paths (`publish_when`, else
    `paths`) trigger a release: shared inputs rebuild and test but do not
    publish, otherwise bytes would change without a version bump. PR CI checks
    that the computed version is not taken by different content.
61. **Manual rebuild is a separate `deploy-services.yml`** using the same
    reusable paths. Auto-deploy ships only PR bytes; a rebuild is an explicit
    exception (`replace_artifacts`) to fix a broken immutable tag.
62. **The app chat is a gateway proxy to the assistant instance.**
    `mcp-gateway` `/v1/chat/*` proxies to the agent-host instance from
    `assistants.yaml`; history lives in the instance (74). The gateway's SQLite
    remains only as the source of a one-time migration.
63. **An Android use case exists only with logic.** A class in
    `features/*/impl/domain` exists if it adds a rule over the repository; no
    pass-through wrappers, the ViewModel takes the repository interface.
64. **Android feature data is a repository over `EntityStore` in the feature
    scope.** The repository (`core/data` `EntitySource`) is the single source of
    truth: a `StateFlow` of entities and load state; mutations update the store
    from the server response (toggle and delete optimistically with rollback);
    background sync does not overwrite local records. Lists, editors and the
    home screen subscribe to the store, so no hand-made "data changed" events.
    Repositories live in the feature's Metro graph extension (`FeatureScope`)
    while they have owners (ViewModel, service, toolbar chip) and 5 s after the
    last one; on going to background an empty scope is cleared at once. A screen
    can host other features' sections through their api (`ScreenSectionKey`)
    and flow ViewModels (`flowViewModel`) that live while the flow is in the back
    stack. Why: one data instance for all screens without eternal singletons or
    manual reloads.
65. **Android reads from the store and asks the server only on a signal.**
    Showing a screen or switching tabs makes no request. Requests happen on the
    feature scope's first load, pull-to-refresh, own mutations, and
    `SyncSignal`: a silent FCM `type=sync` (`entity`, `op`, `id`, no content)
    that the scheduler sends through phone-push (`POST /v1/push/sync`) after
    every mutation and engine tick, except to the device in `Home-Device-Id`,
    plus `Stale` when the app returns from background after more than
    `StalenessPolicy` (5 minutes). Signals go to repositories (`core/data`
    `SyncSignals`), not ViewModels or `AppEventBus`. Why: requests on every tab
    were wasteful and data went stale after changes from other devices and the
    speaker.
66. **CI: parallel steps, one Bazel invocation per job, a full report.** Setup
    and independent checks run as background steps (`background`/`wait-all`);
    Bazel runs once per job (`bazel test --keep_going`), since parallel
    invocations on one output base block each other. The Home app is three units
    and three parallel jobs: `android-app` (APK, `apk_*` tests, distribution
    version), `android-app-tests` (`android_tests`) and `android-app-lint`
    (Android Lint and detekt). The APK builds for arm64 and tests/lint for
    x86_64, so they share few actions; on 4 vCPU one uncached job took about 28
    minutes and three jobs about 16 (measured 2026-12, PR #568). Every check
    runs to the end and the job fails listing all failures (`step_report.mjs`,
    `bazel_report.mjs`). Rules: `TESTING.md` (CI).
67. **Notification history lives in the scheduler, per deviceId.**
    Notifications and find-phone requests share the SQLite with `push_devices`
    (schema v7): `notifications(id, device_id, type, title, body, deep_link,
    created_unix, read_unix)`, index `(device_id, created_unix DESC)`, at most
    200 rows per phone; deleting a device deletes its history. phone-push writes
    a row per delivered `deviceId` after a successful delivery; the row `id` is
    put in the FCM `data` in advance, so a retry is idempotent and a write error
    does not break delivery. Reads and mutations are plain JSON next to
    `/v1/push/devices` (`/v1/push/history`), with the device taken from
    `Home-Device-Id`, not the body. After a change the scheduler sends a
    targeted sync push `entity=notifications` only to the history owner
    (`targetDeviceId`), skipping the phone that made the request (it updated
    optimistically). Why: history is home server state; `mcp-gateway` owns the
    app chat (62), not notifications; and a local DataStore copy diverged
    between devices and did not survive a reinstall.
68. **Android paging: one PagedList and a pure reducer.** A cursor list is built
    from `PagedSource`, `PagedList` (sole owner of `StateFlow<PagedState>`) and a
    pure `PagingReducer` (`Refresh`, `Reload`, `LoadMore`, `Retry`), so
    transitions are tested without coroutines. Edits are
    `ListEdit.Update/Remove/UpdateAll` through `commit`, rolling back only their
    own keys; hidden keys filter the current list and incoming pages, with no
    `pendingDeletes` in the repository. `PagingHandler` handles shared
    `PagingIntent`/`ListItemIntent`, `UndoableRemoval` keeps undo over
    `UndoWindow`; a screen describes only its own intents. `PagingBinder` wires
    RecyclerView, `ConcatAdapter`, `ListStateViews`, SwipeRefresh and load-more
    in one call, and `SwipeActions` declares actions without a hand-written
    `ItemTouchHelper`. Why: the old `Pager`/`PagingDelegate` were thin wrappers
    and intents and undo were duplicated per screen.
69. **App access uses modules, not roles.** The source of truth is the
    scheduler SQLite (schema v10): `app_tokens` (name, sha256, modules, owner)
    and `access_meta.revision`; no plaintext. Each app endpoint belongs to
    exactly one module: `base` (`GetStatus`, `/v1/me`, push device
    registration), `home` (`/v1/catalog`, `EnqueueTask`, `CancelTask`),
    `scenarios`, `alarms_timers`, `intercom_call`, `notifications`, `chat`,
    `vpn`, `system`, `infra_reports` (reserved), `alerts` (alert message and
    push filter), `secrets` (`secrets-gateway /v1/secrets/*`), `admin`
    (`/v1/access/*`). Every valid token gets `base`. The legacy «Мама» token
    temporarily has every module except the owner-only `admin` and `secrets`,
    so phones, HA and old APKs do not regress before named tokens are handed
    out; narrowing it needs its own decision. The owner has every module and
    cannot be revoked or lose `admin`. Every service checks through the shared
    `home-app-auth` crate; a missing module returns
    `403 {"error":"module_forbidden","module":"…"}`. Other services pull the
    snapshot (`GET /v1/access/snapshot`, service token): refresh 30 s,
    singleflight, fail-closed after 1 h without a successful refresh; sync
    `entity=access` is published, Android handling comes separately. Why: one
    module list and one check instead of roles, copy-paste and drift between
    services. Service-to-service calls use the separate `service_token`, never
    app tokens; it is mandatory everywhere with no legacy fallback, and the
    scheduler refuses to start if it equals an app token. ESO passes only
    explicit keys, all created in OpenBao before deploy
    (`admin:service-token-init`); finishing a rotation writes `""`. Push devices
    and VPN peers are bound to `token_id` (v9/v10); legacy rows are assigned to
    «Мама» at start; a push device can be taken over with the same FCM token or
    by the owner, a VPN peer only by the owner. `EnqueueTask/CancelTask` for
    `home` are limited to `control`/`home.control`.
70. **App secrets go through a separate owner-only gateway over OpenBao.**
    `solutions/secrets-gateway` reads and writes KV v2 through the Kubernetes
    auth role `secrets-gateway` with its own audience (no root/operator token).
    The owner chose to open the whole catalogue to the phone except the core:
    `openbao/*`, `infra/vpn/client-ca`, `k8s/flux-system/*`,
    `k8s/home-assistant/scheduler-auth`, `k8s/home-assistant/secrets-gateway`;
    everything else, `infra/*` and `ci/*` included, is reachable. The list is
    `manifests/deny.json`; `policy.hcl` is generated from it and the service
    reads the same file from a ConfigMap, so code and policy cannot diverge.
    Policy: read/update/delete on `secret/data/*` (delete is a soft delete of a
    version), read/list on `secret/metadata/*`; destroy, metadata delete,
    undelete and sys/auth/identity denied. Module `secrets` is owner-only: the
    scheduler store and admin API refuse non-owners; the owner has it
    implicitly. Reveal needs a 5-minute session opened by a phone key signature;
    update/rollback/delete need a signature over the exact operation, CAS, and
    no update of a soft-deleted version (71). Signature and enrollment code
    failures get exponential backoff and a global limit; used nonces are kept on
    a PVC so a restart cannot replay a signature. The API offers only a soft
    delete of the latest version and CAS writes; no destroy. Every access is
    logged without values and pushed through phone-push with `module=secrets`
    (owner devices). Why: the phone manages secrets without an operator token
    and without widening app tokens; values stay in OpenBao.
71. **Secrets step-up uses a key bound to the phone.** TOTP is replaced by a
    non-exportable EC P-256 key in the Android Keystore (TEE)
    with authentication on every use: `timeout 0`,
    `BIOMETRIC_STRONG | DEVICE_CREDENTIAL` on Android 11+, signing through
    `BiometricPrompt.CryptoObject`. Enrollment uses a one-time code from
    `admin:secrets-device-enroll` (15 minutes, stored hashed in OpenBao,
    single-use, constant-time, with backoff): the app sends the public key, the
    key attestation chain and the code. The server checks the chain up to pinned
    Google Hardware Attestation roots (RSA and ECDSA), `attestationChallenge`
    against the issued nonce, `securityLevel` TEE or StrongBox, the leaf public
    key, verified boot `VERIFIED` and `deviceLocked=true` (else refusal), then
    stores the key and device id in `k8s/home-assistant/secrets-gateway-device`.
    That path is hidden from the HTTP API only by a code check: `deny.json`
    cannot cover it because it generates `policy.hcl` and the pod needs access.
    ESO does not sync the path. Re-enrollment replaces the key, `--revoke`
    deletes it, and the service reads it per request, so revocation needs no
    restart. A challenge is 32 random bytes bound to token id, action,
    path/key/version and a 60-second expiry; the ECDSA-P256 signature is checked
    in Rust (`p256`); nonces are single-use and recorded on the PVC; an update
    also binds the hash of the new value. Reveal exchanges an `action=session`
    signature for a 5-minute session; update/rollback/delete sign the exact
    operation. The key is created with `setUnlockedDeviceRequired(true)`;
    `setInvalidatedByBiometricEnrollment(true)` has no effect on keys that allow
    device credentials, so after a biometric change the key may keep working and
    revocation/re-enrollment are explicit operations. Step-up needs Android 9
    (API 28) although the app's minSdk is 26. Why: a TOTP code can be seen or
    forwarded; the key never leaves the secure element and every operation is
    confirmed by biometrics or the device password.
72. **One assistant instance per purpose.** Personal and work agent-host are
    separate processes, PVCs, Telegram bots and secrets, deployed from the
    shared chart `projects/home/kubernetes/agent-host/chart` with an `instance`
    parameter, a Kustomize base and an overlay per instance. An instance lives in
    namespace `agent-host-<instance>` without `hostNetwork`, with a default-deny
    NetworkPolicy (DNS and public 443) and a namespaced `SecretStore`; the
    shared ESO role and `ClusterSecretStore` cannot see its path or namespace.
    The CLI agent's destination domains are limited by a CONNECT proxy inside
    agent-host (`egress.allow_hosts`), because NetworkPolicy cannot match
    domains. Access is owner-only: one numeric id from the secret; other updates
    are silently ignored and the bot leaves groups and channels. There are no
    long-lived CLI tokens: the owner logs in once with the CLI's normal
    interactive login in the pod (`agent-host login`), and the CLI stores and
    refreshes its credentials in its config directory on the PVC; the shell
    never reads or passes them.
73. **Instance work content comes from an external workspace, not the
    monorepo.** The monorepo holds only the shared agent-host mechanics.
    Everything about the instance's purpose (instructions, MCP servers, tool
    policy, prompts, skills, egress domains, default bb project) arrives at
    runtime from a cloned git repository (`workspace`) and the OpenBao secrets
    `k8s/agent-host-<instance>/{workspace,mcp-env}`. The overlay
    `.agent-host/instance.yaml` only extends the base config and passes the same
    checks (it cannot set arguments, built-in tools or permission modes); an
    invalid overlay is not applied: the instance runs on the base and reports it
    in `/health` and to the owner. Tokens live only in the instance secret: git
    gets its token through askpass, the CLI only as environment variables the
    overlay references as `${NAME}`. bb limits thread control from the
    assistant, not the client: each instance has its own SSH key with forced
    command `bb-dispatch --client <id>`, its own HMAC secret and profile list in
    the `home-dispatcher` plugin; the thread's machine comes from the profile
    policy in `profiles`.
74. **Assistant chats have one store in the agent-host instance.** Sessions,
    messages, attachments and chat events live in the instance SQLite (crate
    `home-chat`); the app (through the mcp-gateway proxy), Telegram and voice
    are views into it, so a Telegram chat shows in the app at once and vice
    versa. Each instance has one system speaker session that receives all
    voice; a voice turn sees only a window of recent turns with CLI session
    rotation and a mechanical summary, while full history is kept. Turns of one
    session queue instead of being rejected. The old gateway store is only read
    for the one-time migration and stays until a separate decision.
75. **The personal assistant is agent-host; Hermes is retired (2026-11).**
    Personal-profile voice, the app's personal tab, the personal Telegram bot
    (same token), alert replies (quote to `quote_context`, skill `alert`),
    reports (`report`) and the HA conversation agent `conversation.assistant` go
    to `agent-host-personal`. voice-proxy is its own Deployment in the `runtime`
    release (Flux `app-voice-runtime`) with a route table without `legacy`; the
    app panel is `/v1/assistant/*`. App chats were migrated by the gateway from
    `chat.db`/`chat-personal.sqlite` (marker `.migrated`, source kept); Hermes
    state.db sessions (Telegram, voice) were not migrated. One poller per token:
    `app-agent-host-personal` depends on `app-voice-runtime`, and the new
    voice-proxy takes host port 8643 only after the Hermes pod ends. Hermes data
    is kept: PV/PVC `runtime-hermes` (Retain, `helm.sh/resource-policy: keep`)
    at `/srv/k3s/volumes/runtime-hermes`; a `tar` copy in
    `local-data/local/backups` and the nightly K3s VM vzdump. Deleting the
    volume, the OpenBao paths `k8s/home-assistant/hermes-{environment,config,chat-relay}`,
    the field `infra/kubernetes/values-private#hermes_private_yaml`, the
    `workloads.hermes` block in `runtime-values` (no longer rendered) and the GHCR
    packages `hermes`/`hermes-config` needs a separate owner decision.
76. **Flux image automation pulls service images (2026-12).** On merge CI only
    tags `1.0.<N>` (N is `git rev-list --count --first-parent` of `develop`).
    An ImageRepository/ImagePolicy per image (`filterTags ^1\.0\.[0-9]+$`,
    semver, `digestReflectionPolicy: Always`) and ImageUpdateAutomation
    `home-app-pins` write with setters to `deploy/home-apps`, not to the
    protected `develop`, with a separate write deploy key
    (`k8s/flux-system/git-deploy-key-write`); the read-only key stays with
    `flux-pins`. To force it: Receiver `deploy-now` (`generic`, token
    `k8s/flux-system/receiver-token`) on the public `/hook/` path of the same
    ingress, called by job `notify-flux` after every merge and by workflow
    `deploy-now`.
77. **station-updater in K3s updates the station without approval (2026-12).**
    The `Station` Environment approval existed only because a job held VPN and
    OpenBao secrets. Deployment `home-assistant/station-updater` (stdlib Python
    in a pinned `python:3.13-alpine`, code from a ConfigMap) reads
    `ImagePolicy/pulsar-firmware` (`^v\d+\.\d+\.\d+$`, semver) every 30 s and
    installs a version newer than `installed_version` through HA
    (`update_entity`, `update.install`, 90 s of stability, `motion_allow`). It
    never downgrades. Rollback is the station's supervise.sh (`.prev`); a
    version after which the station rolled back or did not come up is marked
    failed and not reinstalled until `input_button.station_firmware_update` is
    pressed. The button and Receiver `deploy-now` request an immediate
    `pulsar-firmware` scan.
78. **Desktop units update themselves (2026-12).** `bulb-engine` on Windows
    checks every `update.hours` (6) for the highest `X.Y.Z` tag of
    `bulb-engine-windows`, verifies the blob digest and `SHA256SUMS`, swaps the
    exe through `.new`/`.old` and restarts; `bulb-engine update` runs it by
    hand. It never goes below the recorded `release.json`. The logon provider
    cannot be swapped hot (LogonUI holds the DLL): the engine with
    `update.logon_provider` stages the verified DLL, and the SYSTEM task
    `HomeKompLogonApplyStaged` rechecks it against `SHA256SUMS` from GHCR at boot
    and installs it. The macOS engine is not published to GHCR.
79. **A merge builds and publishes; no promotion (2026-12).** PR CI only builds
    and tests; `deploy-home` on merge builds the affected units and publishes
    `1.0.<N>` images and native version tags (`publish-oci.sh`). The
    `tree-<hash>` tags, `promote.mjs`, `deploy_base.mjs`, PR-head and history
    fallbacks, `native / version guard` and the `deploy-home` concurrency group
    are gone; the routing base is `github.event.before`. Supersedes 36.
80. **Publishing only from develop (2026-12).** PR CI (`ci.yml` to `_ci.yml`)
    never gets `packages: write` or `attestations: write`: `_unit.yml` builds
    images without push and `_native.yml` publishes nothing. Push and
    attestation are the separate reusables `_unit-publish.yml` and
    `_native-publish.yml`, called only by `_deploy-home.yml` and
    `deploy-services.yml` (the native one through `_native-release.yml`); publish jobs and the rebuild `select` run under
    `github.ref == 'refs/heads/develop'` (`publishPermissionProblems` in
    `ci:units`). The cost is a second build job on merge. The `bulb-engine` and
    logon provider updaters accept only files with SLSA provenance from
    `refs/heads/develop` of these two workflows; the bundle's Sigstore
    signature is verified cryptographically (`sigstore-verify` with a `ring`
    provider, SAN `_native-publish.yml@refs/heads/develop`, Build Config URI one
    of the two workflows), and `apply-staged.ps1` calls `bulb-engine
    verify-release` for it.
81. **Linux Bazel units in PRs share one `bazel-linux` job (2026-12).** Instead
    of a matrix per unit, `_ci.yml` runs one job over the union of targets of all
    affected `bazel` units: one `bazel test --keep_going
    --build_tests_only=false` (`mise run ci:union`), one Rust/Bazel cache
    restore, images without push on the same server, a per-target report
    (`bazel_report.mjs`); `gate` reads the result as before. Why: the matrix paid
    for checkout, mise, cache restore and cold analysis in every job. Tests under
    build patterns now run. Native (Windows, station), the pulsar armhf/aarch64
    build, Android, Python, JS, quality and deploy-control stay separate.
    Publishing on `develop` is unchanged. PRs write no caches for mise and zig
    either (`cache_save`, `use-cache`, radio/ssh through restore plus save),
    checked by `workflowCacheWriteProblems` (49).
82. **`bulb-engine` is a wallpaper engine and Bulb is one wallpaper (2026-12).**
    The core (desktop hosting, lock screen, screensaver, render loop, audio and
    `Signal`, now playing, weather, clock, HUD, config, install, self-update)
    does not know what a wallpaper draws; the `Wallpaper` trait draws into a
    shared render pass before the HUD panels. Built in: `bulb` and `shader` (WGSL
    with a prologue and a standard uniform), chosen by `[wallpaper]` with
    `screens` by monitor name. Wallpapers are in-process Rust, no scripts.
    Install names (`bulb-engine`, `Bulb\Wallpaper`, `Bulb.app`,
    `home.bulb.engine`, `bulb/engine.toml`, OCI `bulb-engine-windows`, the
    provenance subject) stay because self-update, TCC permissions and the logon
    provider depend on them; a rename would need a two-phase release. Details:
    `solutions/bulb/engine/docs/WALLPAPERS.md`.
83. **Voice does not write to a fixed bb work thread (2026-12).** The work
    profile already goes to `agent-host-work` (`work=assistant`), so the
    `thread` route in mcp-gateway, `MCP_BB_DISPATCHER_THREAD_ID`, the plugin
    setting `dispatcherThreadId` and that thread's nightly compaction
    (`compactAt`, schedule `dispatcher-compaction`) were removed. The proactive
    answer feed (`updates` in the plugin and the `bb-dispatch` bridge,
    `/v1/voice/updates`, the voice-proxy poller) went too: it read only that
    thread. Personal agent mode works without it: the utterance returns
    `threadId`/`afterSeq`, the proxy fetches a late answer through
    `/v1/voice/result`, and plugin thread compaction stays threshold-based in
    `send`. The old `thread` route value is no longer parsed; leftover
    `MCP_BB_DISPATCHER_THREAD_ID` and `VOICE_UPDATES*` are ignored.
84. **The wallpaper engine core is a crate without Bulb; wallpaper packages
    (2026-12).** `wallpaper-engine` (`solutions/bulb/engine/core`) does not
    depend on crate `bulb`; Bulb is crate `bulb-wallpaper`, and the
    `bulb-engine` app builds the registry from the core and Bulb. Audio features
    are copied into the core and a test checks bit-exact agreement with `bulb`:
    `bulb` also builds for wasm and Android, and pulling it into the core for
    120 lines of DSP is worse than a tested copy. A registry entry declares a
    wallpaper's config sections; the core stores them as tables and validates
    through the registry. Wallpaper packages (`wallpaper.toml`, WGSL passes,
    textures, feedback targets, parameters) load without a rebuild, are checked
    by naga before the GPU, and fall back to the default wallpaper on any error.
    No scripts in packages (82). Install names stay.
85. **Pulsar speech volume is one setting (2026-12).** The upstream "Assist
    response gain" (key 48, `speech_gain_db`, peak limiter) is removed from the
    fork. Speech already follows the announcement volume on the volume curve;
    a second dB multiplier pushed answers above music and duplicated the
    control. Key 48 is never reused; `speech_gain_db=` in an old `state.conf`
    is ignored. Details: `projects/station/pulsar/RICARDO.md`.
86. **Pulsar speech is always louder than music (2026-12).** The announcement
    volume is a floor: speech plays at
    `max(curve(announcement), curve(master))`, never above unity channel gain
    (`clamp_gain` in `pulsar-media`). On models with hardware volume (Midi) a
    channel cannot exceed master, so speech plays at master and the headroom
    over music comes from ducking: music during speech is at most
    `speech − 12 dB` (in practice x0.15, −16.5 dB) with the same ramps. No gain
    above unity, so no limiter. Default 0 % (speech at master). Details:
    `projects/station/pulsar/RICARDO.md`.
87. **macOS wallpaper frames have no blit or compute (2026-12).** The Metal
    driver on Apple Silicon holds about 90 MB of pools while frames contain a
    blit or compute, even a single 16-byte uniform write. So frame uniforms go to
    mappable buffers (`MAPPABLE_PRIMARY_BUFFERS`, three slots), and the HUD probe
    copies rows every 8 s on a stable background instead of every 0.25 s.
    Windows is unchanged. New render code must not add per-frame copies, compute
    or `write_buffer`. Details: `solutions/bulb/engine/README.md` (macOS
    memory).
88. **The macOS HUD probe does not copy from the drawable (2026-12).** With
    music the adaptive palette probe runs every 0.25 s, and
    `copy_texture_to_buffer` kept the driver pool from 87 alive: 342 MB
    footprint on two screens versus 258 MB without adaptation. On Metal a render
    pass reads the rows under the panels: the drawable as a read-only storage
    texture, written to a `STORAGE | MAP_READ` buffer. Same rate and palette,
    258 MB. DX12 and Vulkan still copy. Details:
    `solutions/bulb/engine/README.md`.
89. **Own lexical code index for agents (2026-12).** `solutions/code-index` ranks
    files by words (BM25, no model, no daemon, no network), and `context`/`show`
    print the functions themselves instead of a file list: the tokens go into
    the reading rounds after a search. Input tokens of an agent against plain
    grep and reads: 21% fewer on 24 unseen questions with the prototype, 33%
    fewer on the 12 development questions with this version; correctness did
    not change. Rejected: code graph tools (no gain on this repository), an
    embedding model (no gain that pays for the model) and mmap of the index (no
    gain over plain reads). It ships like 34: one public OCI artifact with
    macOS arm64 and static Linux x86_64 programs, both cross-built on Linux with
    zig. Only the owner registers projects.
90. **Own agent hub with a blind relay and grants on the node (2026-12).**
    `solutions/agent-hub` gives a phone or PC access to agent programs on own
    machines. TLS 1.3 runs from the client to a guard on the node with both keys
    pinned at enrolment; the relay copies bytes and holds nothing a node accepts.
    A grant is a P-256 signature over a DSSE v1 statement that the node wrote,
    bound to the TLS connection by its exporter value, and expires on a clock that
    counts suspend. Rejected: a public or private CA (whoever controls DNS or the
    CA key becomes every node), bearer tokens (the relay could replay them) and
    parsing the protocol of the app in the core. The app stays unmodified and only
    its adapter knows its name. On a Linux node the assistants get a T3 Code of their
    own; on a node the owner runs (94) they share the T3 Code of the owner. The
    signed statements are frozen; other messages
    change by addition. Kotlin gets the messages from `java_lite_proto_library`,
    the first generated protobuf code for Android here; `home.v1` keeps its JSON
    DTOs.
91. **The agent node has no network of its own (2026-12).** Each app instance of
    `projects/home/node` runs in a namespace with loopback only. systemd opens the
    proxy socket inside it, and the proxy runs outside under its own account.
    Rejected: a veth pair with rules (a wrong rule opens the LAN) and Squid (a
    large parser where one method on one port is enough). T3 Code and the agent
    programs come in one attested bundle, pinned by SHA-256, and only a person on
    the node starts an update.
92. **Agent hub guard: timed grants in memory, one owner role that approves (2026-12).**
    `hub-guard` keeps the grants of owners and viewers only in memory, so a restart
    closes them. It runs as its own account, except on a node the owner runs (94).
    The access of an assistant lasts until it is revoked, because a voice or chat
    service has nobody at hand to renew it. That grant is stored as the approval the
    owner signed and is checked again at each start. Accepted: whoever can write as the
    guard account can put back an older file with a revoked grant. Only an owner
    approves, also for viewers and the assistant. Actions that take access away
    work even when the log or the disk fails; actions that give access need a
    written record first. The guard listens and an adapter connects, one socket
    per app and mode, so the socket names the app and the guard checks the account.
    The checks of Android key attestation moved out of `secrets-gateway` to
    `packages/rust/android-attestation`; each caller picks its own policy.
    Rejected: probing apps for their state (traffic without a grant) and a revoked
    key list from the network (the guard reaches only the relay).
93. **Hub devices get the whole LAN (2026-12).** Every device of the agent hub has
    the same VPN access as the owner's phone. Rejected: firewall rules on CT 102
    that let a new peer reach only the two hub ports.
94. **A Mac node is an ordinary program of the owner (2026-12).** `mac-node` in
    `projects/home/node` keeps guard, T3 Code and adapter in `~/AgentHub`, runs them
    as the owner with the agent programs and logins the owner has. The owner starts
    it, or switches on autostart: a LaunchAgent of the owner, off after an
    installation. launchd starts a small launcher whose bytes do not change with the
    version, because macOS ties the access to Desktop and Documents to the exact
    program that launchd started. Assistants work in the same T3 Code, so the owner
    sees their threads in the T3 app; before that bb started such agents as the owner
    too. The guard and the adapter limit an assistant to its targets, but an agent it
    starts has the rights of the owner. Accepted: a process of the owner can read the
    node key and change the rules of the guard. Rejected: an own account and system
    services for the guard (`sudo` and changes to the system of a working machine), an
    own account for the agents (no keychain, no access to the projects), launchd
    starting `mac-node` itself (macOS would ask for the folders after every update),
    downloading the agent programs (a second copy to update and sign in) and a T3
    policy file (it also limits a desktop T3).
95. **The Mac sends copies of its T3 threads and the home server cannot read them (2026-12).**
    One archive a day, encrypted on the Mac to a public key; the private key is only in
    the password manager of the owner. The key of the sender can add one file per day
    and nothing else, and rotation (7 daily, 4 weekly) runs under another account. The
    weekly copy is the oldest of its week, so a stolen key needs more than 21 days to push
    out every good copy. Google Drive gets the same set outside of the restic repository,
    because the archive is already encrypted and does not deduplicate. Rejected: the
    server fetching from the Mac (it would need access to a working machine), `rclone sync`
    (its login also reaches the restic repository) and a copy of the T3 database (it holds
    sign-in sessions and every project). The owner names each project, a new one is not
    copied. The sender is a part of the Mac node instead of an own launchd job, so it runs only
    while the node does.
