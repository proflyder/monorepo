# Architecture

Current facts and versions: `STATE.md`; network and ports: `NETWORK.md`;
secrets: `SECRETS.md`; decisions: `DECISIONS.md`; branch flow: `GIT.md`.

## Components

```text
Internet
  ├─ VPN 443/tcp+udp ──► CT 102 vpn (ocserv): groups lan / full / ci
  │      lan: 10.77.0.0/24 → home LAN, DNS 192.0.2.1
  ├─ VPN 51820/udp ───► CT 102 vpn (WireGuard wg0): 10.77.2.0/24, like full;
  │      the scheduler issues peers (/v1/vpn/profile), the CT pulls /v1/vpn/peers
  └─ Cloudflare Tunnel ─► K3s cloudflared
         public: /repository/* → Nexus (read-only CI cache),
                 /hook/<sha256> → Flux Receiver
  │
  ▼
router/DNS 192.0.2.1
  │ LAN 192.0.2.0/24
  ├─ Proxmox PVE .26 — Ethernet / Wi-Fi 4addr uplink
  │    ├─ HAOS VM 100 .28 — HA + MA + Matter add-ons
  │    ├─ K3s VM 101 .27 — Traefik, OpenBao, ESO, STT/TTS,
  │    │                    agent-host, scheduler, currency-bot, observability
  │    └─ CT 103 bb .30 — bb server, SQLite, profiles/home-dispatcher plugins
  ├─ Station Midi .13 — Pulsar, ESPHome, Sendspin
  └─ Mac .11 — DHCP, workstation (bb threads)
```

- PVE is the hypervisor; VMs get L2 through `vmbr0`.
- HAOS is the only HA runtime; MA and Matter are add-ons, not K3s.
- K3s runs the real-time apps, scheduler/ha-bridge/ha-control/ha-scenario,
  intercom, agent-host (`agent-host-work`, `agent-host-personal`),
  currency-bot, Nexus, OpenBao/ESO and observability.
- The VPN CT is the main entry from outside; the Cloudflare Tunnel exposes only
  the two routes listed in `NETWORK.md`.
- The station is an ESPHome satellite of HA and a Sendspin player; `maind` is
  stopped.
- The scheduler is the only owner of schedules and timers; `ha-bridge` executes
  the `home` queue, `ha-control` the Home catalogue and the `control` queue.
- currency-bot is the Rust rates backend: SQLite on a PVC, alerts to a Telegram
  channel with the personal assistant's bot token, an internal JSON API.
  Commands and rate questions go to the assistant through mcp-gateway
  `currency_*` (`solutions/currency-bot/README.md`).
- intercom is the Rust WebRTC signalling for phone-to-speaker calls: SDP/ICE
  relay, server-streaming `Watch`, internal name `intercom.home.<home-suffix>`
  through Traefik; media goes P2P.
- Nexus caches CI artifacts: Maven, Google Maven, PyPI and npm through separate
  proxies; the read-only public path `/repository/*` goes through the Cloudflare
  Tunnel.
- mcp-gateway is the single MCP server for infrastructure: reads
  Prometheus/Alertmanager/Loki/Kubernetes and a confirmed rollout restart.
  Assistants (agent-host) have no Kubernetes API access of their own; all of it
  goes through the gateway (ClusterIP, Bearer, no ingress). It also hosts the
  `bb.read`/`bb.act` groups for personal agent threads and the voice route
  `/v1/voice/*`; it reaches bb only through an SSH forced command to CT 103, or
  the personal assistant when `MCP_AGENT_WORK=assistant`.
- Agents start in bb or, after the switch, in T3 Code on an agent hub node
  (`agents.backend` of each agent-host instance). Each instance is its own hub
  client with the role `assistant`; the gateway is not one. On a Mac or Windows
  node, which the owner runs, assistants share the T3 Code of the owner, and
  their threads are in the owner's T3 app. A Linux node gives them a separate one.
- The bb server (CT 103) holds bb and its SQLite and publishes no inbound
  ports. Home services touch bb only through the `profiles` plugin (work/personal
  isolation, provider and machine allowlist) and `home-dispatcher` (eight
  methods for voice and assistants). Threads and agents run on bb machines; voice
  writes only to agent-mode threads of the personal profile that the plugin
  created. There is no fixed work thread and no `updates` feed (decision 83).
- The Mac handles control, tests and recovery, and is a bb machine.
- agent-hub (`solutions/agent-hub`) is planned as the own way to agent machines:
  connector, blind relay in K3s, guard on each node (decisions 90 to 92). Open parts
  are in `PENDING.md`; only the relay runs, without nodes, and bb stays in use.

## Flows

### Voice

1. Pulsar: VQE plus the on-device wake word, then ESPHome `:6053`.
2. HA pipeline: GigaAM v3 primary, Whisper fallback.
3. Local intents (lights, music, timers, alarms) stay in HA and the canonical
   SchedulerService; HA remains the sound executor.
4. Free speech goes to `voice-proxy` (`solutions/voice-proxy`): first an exact
   cancel guard, then the profile from `input_select.ricardo_voice_profile`,
   then `mcp-gateway /v1/voice/utterance`:

   ```text
   profile unreadable          → «Не могу подтвердить профиль.» (spoken refusal)
   work                        → agent-host-work
   personal + agent mode       → bb home-dispatcher → active thread
   personal                    → agent-host-personal (the speaker session) → Piper Puriso
   ```

   Profile routes: `assistant-routes.yaml` of the `runtime` release and the
   gateway's `MCP_VOICE_PROFILE_ROUTES`. The work profile never falls back to
   the personal instance: if the gateway is down it says a short refusal. A late
   thread answer is spoken through `script.schedule_announce`.
5. Infrastructure questions ("check the services", "why is X down") go from the
   personal assistant to `mcp-gateway` (MCP Streamable HTTP, Bearer): reads
   only; a restart needs a voice or Telegram confirmation and is one two-step
   action. Spawning an agent from app or Telegram is `agent_prepare_spawn`,
   confirmation, `agent_confirm`; by voice it is a spoken question and
   agent-host's `agent_thread_start` after «да». Personal profile only.
6. TTS, announcements and alarms play on Pulsar; Pulsar owns no alarm or timer
   state.

### Music

- MA in HAOS (add-on); Spotify Connect.
- The Sendspin player on the speaker; source router `Music Assistant` /
  `Spotify Connect`.
- Voice play/volume go through HA scripts; Connect through the Spotify Web API.

### Network and HTTPS

- PVE `home-uplink`: exactly one physical uplink, Ethernet when it has carrier,
  otherwise Wi-Fi 4-address/WDS. Never both in the bridge.
- VMs keep `.27/.28`, L2, ARP/mDNS/IPv6; no NAT, no PCI passthrough.
- Traefik in `hostNetwork` (`80/443`) serves `ha`, `grafana`, `alarms`,
  `control`, `currency`, `intercom`, `secrets`, `vault`, `passwords` and `nexus`
  as `https://<name>.home.example.com` with a wildcard Let's Encrypt
  certificate from cert-manager (ACME DNS-01, Cloudflare).
- Outside traffic arrives through the VPN. The exception is the Cloudflare
  Tunnel `home-k3s`, which publishes only `ci-nexus.<public-zone>` path
  `^/repository/` to Nexus (everything else is 404). The Traefik allow-list
  admits LAN and the pod CIDR; VPN clients arrive NATed from the CT address.
- Station: egress guard; public WAN and Yandex are closed, only `tcp/443` to
  GitHub's public IPv4 ranges is allowed for the updater.

### Secrets

```text
GitHub Actions ──OIDC──► OpenBao jwt roles android-distribute / android-release /
                              │  android-cleanup (Environment Android)
                              │  secret/ci/android-distribute
                              ▼
                         VPN group ci → Traefik 443 → HA/OpenBao

OpenBao KV v2 secret/k8s/* ──► ESO ClusterSecretStore/openbao
                              │  Kubernetes auth
                              ▼
                     application Secrets in their namespaces
```

- OpenBao is the only source of truth for secrets: raft on a local PV, static
  auto-unseal, audit to stdout and Loki, UI at `vault`.
- External Secrets Operator syncs `secret/k8s/*` into application Secrets;
  deploy scripts never write them. Paths: `SECRETS.md`.
- CI has no inbound access to K3s. Private app env lives in
  `secret/k8s/flux-system/app-settings` and the `runtime` release values in
  `secret/k8s/flux-system/runtime-values`; ESO creates
  `flux-app-settings`/`runtime-values` from them and Flux substitutes them on
  apply.

### CI/CD

```text
branch <type>/<name> → PR → ci.yml (wrapper) → _ci.yml (units.mjs, reusable) → ci-ok
   → squash merge into develop
   → deploy-home.yml (push wrapper) → _deploy-home.yml plan (units.mjs)
        → images: build, push 1.0.<N> + provenance to GHCR → notify-flux (Receiver)
             → Flux image automation: setter → machine branch deploy/home-apps
             → Flux: ConfigMap/home-app-images → applies workloads from develop
        → station-updater in K3s: new pulsar-firmware version → HA update.install
```

- Flux applies every app (scheduler and executors, wakegrant, intercom,
  currency-bot, mcp-gateway, runtime, agent-host) from inside the cluster: CI
  never joins the VPN, reads OpenBao or calls kubectl/helm. Roll back with a
  revert commit in `develop` (a new version with the old code), not
  `kubectl rollout undo`. A hand edit of a pin in `deploy/home-apps` is
  overwritten by image automation on the next scan; the emergency freeze is in
  `projects/home/kubernetes/flux/README.md` (Rollback).
- `deploy-home` has only `plan`, `images` (`_unit-publish.yml`), `native`
  (`_native-release.yml`: build, then publish, per unit), `notify-flux`
  and `warm-*`. The manual `deploy-services.yml` (on `develop` only) calls the
  same reusables. PR CI only builds and tests and has no GHCR write access
  (decision 80). `station-updater` in the cluster updates the station. The VPN
  group `ci` (only `tcp/443` to K3s) is for the Android OIDC jobs
  (`ci-android`).
- No direct push to `develop`; merging a PR deploys the affected units.
- Bazel's Maven/Google Maven/PyPI/npm downloads in CI go straight from the
  runners, with Nexus as the fallback (second rewrite rule) on 429/5xx/drops;
  pip/npm steps use Nexus when `NEXUS_HOST` and `NEXUS_CI_PASSWORD` are set.
  Flux deploys Nexus, the platform and observability from Git; only OpenBao,
  the host firewall (nftables) and Cloudflare DNS stay manual.
- Service images are built by Bazel `rules_oci` (distroless) and addressed by
  digest in GHCR; there are no Docker builds. A unit may set one package per
  image (`deploy.bazel_images`). `home-deploy converge` is an admin tool only
  (drills, cutover).
- Execution modes (`execute`, `shadow`, `control-*`) are Git state in
  `scheduler/manifests/kustomization.yaml`; drills are `flux suspend`, the admin
  script `scheduler/deploy.sh`, then `flux resume`.

Pulsar lives in the monorepo (`projects/station/pulsar/`). Any merged change
under `projects/station/pulsar/**` is a release; build and publish happen in the
monorepo, with no GitHub Releases or tags:

```text
PR CI (_native.yml): build aarch64/armhf with the computed version
   (platform/ci/version.mjs), radio, SHA256SUMS, --version check under qemu
merge of a PR that touches Pulsar
   → deploy-home plan: unit pulsar → native
   → native (_native-release.yml): same build → publish (_native-publish.yml) → publish-oci.sh →
        ghcr.io/proflyder/pulsar-firmware:<version> and :latest (+ provenance)
   → notify-flux: Receiver deploy-now → ImageRepository pulsar-firmware
   → station-updater (Deployment in home-assistant): ImagePolicy pulsar-firmware
        newer than installed_version → HA update_entity + update.install
        → checks installed_version == version and 90 s of stability;
          the station's supervise.sh rolls back (.prev) and the version is marked failed
```

- CI computes the version: `VERSION` base (`v0.6`) plus the Pulsar commit count
  (decision 60); the updater installs only a strictly greater
  `vMAJOR.MINOR.PATCH`.
- CI cannot roll back (the updater only moves up): use `.prev` and
  `ctl.sh reload` on the station.
- CI unit `pulsar-bazel` (job `bazel-linux` in `_ci.yml`) runs fmt, clippy and
  tests; unit `pulsar` (`_native.yml`) cross-builds both architectures, the
  installer, radio and ssh.

## Data

- Schedules and timers: scheduler SQLite on a PVC; the Home catalogue is live HA.
- Rate history and `sent_alerts`: currency-bot SQLite on PVC
  `currency-bot-data`; logs go stdout, Alloy, Loki.
- HA state: HAOS Supervisor backup.
- K3s data/PVs: `/srv/k3s/runtime`, `/srv/k3s/volumes/*`; `Retain`.
- OpenBao: raft and backups on separate PVs, audit to stdout and Loki; the live
  seal key is Secret `openbao-seal`, recovery keys are with the owner, not on
  disk.
- bb: SQLite and plugin data on CT 103 (`/home/bb/.bb-machines/<host>/`); the
  restorable artifact is `bb server export` (`/var/backups/bb`).
- Application secrets: OpenBao through ESO.
- Recovery: `REBUILD.md`, `KUBERNETES-OPERATIONS.md`.

## Limits

- One K3s node, no HA control plane or distributed storage.
- No public HA, Grafana or OpenBao; LAN/VPN only, except the tunnel routes in
  `NETWORK.md`.
- Offsite backup and the external dead-man switch are live; a verified disaster
  restore on clean hardware has not been done.
- The bb API is not published: the home reaches it only through the plugin and
  an SSH forced command. The voice profile is switched by hand and never
  inferred from speech.
- The station is a single unit with no factory or recovery image.
