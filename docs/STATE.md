# Current state

Current facts only. Addresses are examples (`192.0.2.x`); real ones are in
`secrets/NETWORK.md`. Ports and access classes: `NETWORK.md`; secrets:
`SECRETS.md`; open work: `PENDING.md`; commands: `OPERATIONS.md`. How each
service works is in its module README.

## Host and VMs

- Proxmox VE `9.2.24`, host `pve`, `192.0.2.26`. Hardware: i7-12650H, 32 GiB
  RAM, NVMe 512 GB (system, `local-lvm`), SATA SSD 512 GB for backups only
  (storage `backup`, `/mnt/pve/backup`, `nofail`).
- Uplink: Wi-Fi 4-address/WDS to `vmbr0`, Ethernet as carrier fallback; the
  `home-uplink` service keeps exactly one physical uplink
  (`projects/home/proxmox/wifi-uplink/`). No NAT, no PCI passthrough.
- Nightly vzdump `nightly` at 04:00: VM 100/101 and CT 102/103, zstd,
  `keep-daily=1,keep-monthly=2`, on the same node. The VM 101 dump contains the
  OpenBao raft and Secret `openbao-seal`; never move it off the node
  unencrypted.
- After a full power loss everything comes back by itself in about 4 minutes.

| Guest | Resources | OS | Address | Role |
|---|---|---|---|---|
| VM `100 haos` | 2 vCPU / 4 GiB / 32 GiB | HAOS `18.4`, HA Core `2026.11.0` | `.28` | the only HA runtime |
| VM `101 lab-k3s` | 8 vCPU / 12 GiB / 200 GiB | Ubuntu 24.04, K3s | `.27` | apps, startup order 2 |
| CT `102 vpn` | 1 vCPU / 512 MiB / 4 GiB | Debian 13, unprivileged | `.29` | ocserv + WireGuard |
| CT `103 bb` | 2 vCPU / 2 GiB / 16 GiB | Debian 13, unprivileged | `.30` | bb server, onboot `order=3` |

- Terraform: provider `bpg/proxmox`, state root-only on PVE
  (`projects/home/proxmox/`).
- The bb server runs on CT 103 as user `bb` (systemd user service, data in
  `/home/bb/.bb-machines/<server-host>`); clients connect through bb Connect.
  The Mac is a bb machine where project threads run. The `profiles`
  (`solutions/bb-profiles`) and `home-dispatcher` (`solutions/bb-home-dispatcher`)
  plugins are path sources copied to the CT by hand. The `home-dispatcher` route
  through bb Connect is closed (401); the home reaches it only through the
  `bb-dispatch` SSH bridge. Neither `gh` nor the CLI agent is logged in on the
  CT. Backup and restore: `projects/home/proxmox/bb/README.md`.

## HAOS

- Add-ons: Music Assistant `2.10.9` (UI/API `8095`, stream `8097`, Sendspin
  `8927`), Matter Server `9.3.0` (one node, the LED strip `light.spalnia_lenta`).
- HA automatic encrypted backup daily at 03:30, 3 copies.
- `ha-config-sync` delivers the voice YAML (`projects/home-assistant/ha-voice`).

## K3s

- K3s `v1.35.9+k3s1`, one node, SQLite, data-dir `/srv/k3s/runtime`,
  local-path PVs with `Retain` (`/srv/k3s/volumes/*`).
- Kubelet: logs 10Mi x3, unused image GC after 48 h, up to 4 parallel pulls
  (drop-ins in `agent/etc/kubelet.conf.d/`).
- Namespaces: `home-assistant`, `monitoring`, `traefik`, `cert-manager`,
  `openbao`, `external-secrets`, `currency-bot`, `vaultwarden`, `nexus`,
  `flux-system`, `agent-host-work`, `agent-host-personal`.
- The agent hub relay runs in K3s and accepts the LAN and VPN only
  (`projects/home/kubernetes/agent-hub/README.md`).
- CT 104 `node` is the first agent node (`projects/home/node/README.md`): the guard
  and T3 Code, no sshd, no listener outside loopback, not in the backup job. No
  client is enrolled.
- Under Flux: the platform (ESO, cert-manager, Traefik, routes),
  observability, Vaultwarden, Nexus and every app deploy unit. Manual: OpenBao,
  the host firewall (nftables), Cloudflare DNS.
- Apps in `home-assistant`: GigaAM `10305`, Whisper `10300`, Piper `10200`,
  voice-proxy (`8643`), health exporter `9116`, scheduler (NodePort `30098`),
  ha-bridge, ha-control (NodePort `30099`), ha-scenario, intercom (NodePort
  `30097`), wakegrant (NodePort `30130`), mcp-gateway (ClusterIP `:8080`),
  phone-push (ClusterIP `:8095`), secrets-gateway (ClusterIP `:8096`),
  ha-config-sync (ClusterIP `:9119`). Elsewhere: currency-bot with cloudflared,
  Nexus `:8081`, pve-exporter (`monitoring`).
- Platform versions: `projects/home/kubernetes/versions.sh` and the
  HelmReleases (kube-prometheus-stack `92.14.0`, Loki `20.0.2`, Alloy
  `1.14.3`, Traefik `42.2.0`, cert-manager `v1.21.3`, OpenBao `2.7.2` with chart
  `0.30.6`, ESO `2.14.0`, Vaultwarden `1.37.5`).
- HTTPS `https://<name>.home.example.com` (Traefik, wildcard Let's Encrypt,
  DNS-01 Cloudflare, LAN/VPN only): `ha`, `grafana`, `alarms`, `control`,
  `currency`, `intercom`, `secrets`, `vault`, `passwords`, `nexus`. Grafana is
  also on LAN NodePort `30300`.
- Alerts: Alertmanager (Secret `alertmanager-telegram`) sends only a webhook to
  the app chat; the personal agent-host forwards them to Telegram
  (`chat.alerts.telegram_chat`: a channel, one thread per alert). Dead-man
  switch: `Watchdog` to the Cloudflare Worker `home-heartbeat`
  (`solutions/heartbeat`); silence over 15 minutes raises "home is silent".
  Rules: `home-backup-alerts`, `home-pod-alerts`.

## Secrets

- OpenBao is the only secret source: one node, raft on a local PV, auto-unseal
  with the built-in `static` seal (Secret `openbao-seal`), audit to stdout and
  Loki. The root token is revoked; recovery keys and the seal key are with the
  owner in Bitwarden and Vaultwarden, not on disk. Nightly raft snapshot to
  `/srv/k3s/volumes/openbao-backups`.
- Auth: `userpass` with mandatory TOTP (humans), `jwt` `github` (roles
  `android-distribute`, `android-release`,
  `android-cleanup`), `kubernetes` (ESO and CronJobs). Each workstation has its
  own periodic `operator-kv` token.
- ESO (`ClusterSecretStore/openbao`) creates app Secrets from `secret/k8s/*`.
  Paths and keys: `SECRETS.md`; threat model: `SECURITY.md`.
- Vaultwarden is the human password manager (`passwords`), registration closed.

## CI/CD

- GitHub-hosted runners; unit map `platform/ci/units.mjs`; required check
  `ci-ok`; workflow pattern in `TESTING.md` (CI); branch flow in `GIT.md`.
- A merge into `develop` runs `deploy-home`: job `images` builds and publishes
  `1.0.<N>` tags, Flux image automation commits digests to `deploy/home-apps`,
  Flux applies workloads from `develop`. CI has no inbound access to K3s;
  rollback is a revert commit in `develop`.
- Images live in GHCR by digest (`ghcr.io/proflyder/<name>@sha256:…`), built by
  Bazel `rules_oci`/`rules_rust` (static musl, distroless).
- CI computes native unit versions (Pulsar, logon provider;
  `platform/ci/version.mjs`, decision 60). Tools: `mise.toml`.

## Remote access and VPN

- CT 102: ocserv `443/tcp+udp` (`vpn.example.com`), groups `lan`/`full`/`ci`,
  pools `10.77.0.0/24` and `10.77.1.0/24` (`ci`); WireGuard `wg0` `51820/udp`,
  pool `10.77.2.0/24`, peers synced by `wg-peer-sync` from the scheduler. The
  router does not forward `51820/udp` yet (`PENDING.md`). Setup and commands:
  `projects/home/proxmox/vpn/README.md`; network: `NETWORK.md`.
- Public from outside: the VPN and the Cloudflare Tunnel `home-k3s`
  (read-only Nexus `/repository/*` and the Flux Receiver hook).

## Station

- Yandex Station Midi `cucumber`, `192.0.2.13`; `maind` stopped, OTA blocked,
  egress guard (`projects/station/scripts/station-egress-guard.sh`).
- Software inventory: `projects/station/manifest.yaml` and
  `STATION-SOFTWARE.md`; audit with `mise run station:audit`.
- Pulsar `v0.6.71`, installed by `station-updater` 2026-12-23. `update_attempt`
  in `state.conf` names the version for the first 5 minutes, then clears.
  Rollback: `pulsar.prev` plus `ctl.sh reload`. Fork rules:
  `projects/station/pulsar/RICARDO.md`.
- Local endpointing: key `local_endpointing=` in `state.conf`, on by default,
  survives update, rollback and reboot (`OPERATIONS.md`).
- Wake word «Рикардо»: since 2026-12-18 model v33 (one network distilled from
  the v32 ensemble), cutoff 0.90, window 8, wake event recording on; live
  acceptance and Pulsar CPU not done. Rollback:
  `projects/station/configs/wakeword-personal.json` (v32), then
  `wakeword-v28.json`.
  Details: `WAKE-WORD.md`.
- BLE gateway `Station-Gateway` (`/data/quasar/ble-gateway`): version
  `0.2.0`, revision `12cbe297`, installed 2026-12-23. Update:
  `STATION-SOFTWARE.md`.
- SSH: dropbear from rootfs under `/etc/init.d/S99dropbear`, key
  `~/.ssh/home-lab/station_ed25519`; password login kept as a fallback.
- Ports: `NETWORK.md`. HA entities of the speaker:
  `projects/home-assistant/ha-voice/README.md`.
- Known issue: after a reboot the station sometimes drops off the LAN;
  unplugging power for 20 to 30 s helps (`PENDING.md`).

## Voice and music

- Pipeline: GigaAM v3 primary, Whisper `medium-int8` fallback, Piper
  `ru_puriso2-medium`. Local intents stay in HA; free speech goes voice-proxy,
  mcp-gateway `/v1/voice/utterance`, then the instance's agent-host or bb (by
  `input_select.ricardo_voice_profile`). Routes: `ARCHITECTURE.md`; details:
  `solutions/voice-proxy/README.md`, `solutions/mcp-gateway/README.md`.
- Alarms, timers and reminders live only in the scheduler; voice sets them
  through the personal assistant and the mcp-gateway `time` group. Local
  handling is only stop and snooze.
- Personal assistant: `agent-host-personal` (executor `cli-rpc`, CLI login on
  the PVC), MCP servers HA, MA and `infra` (mcp-gateway), channels voice (the
  speaker session), the app and the personal Telegram bot; HA agent
  `conversation.assistant`.
- Work assistant: agent-host (`solutions/agent-host`) in namespace
  `agent-host-work`, `HelmRelease/agent-host-work`, executor `cli-stream`, its
  own Telegram bot, no HA; instructions and MCP servers come from an external
  git workspace. Deploy and manual steps:
  `projects/home/kubernetes/agent-host/README.md`.
- MA plus the Spotify Connect device on the speaker.
- Windows PC: WoL, shutdown/lock/case lighting through an SSH forced command,
  logon with a `wakegrant` pass through `solutions/windows-logon-provider`. The PC runs logon
  provider `1.3.15`; release `1.4.62` in GHCR is not installed yet
  (`PENDING.md`). Setup: `projects/home/windows-pc/README.md`.

## Scheduler and Android

- scheduler (`solutions/scheduler`): SQLite on PVC `scheduler-data`, schema
  v12, stores UTC only, the client zone comes in the `Time-Zone` header. App
  access uses modules `base/home/scenarios/alarms_timers/intercom_call/
  notifications/chat/vpn/system/infra_reports/alerts/secrets/admin` (tokens in
  `app_tokens`, sha256 only; `secrets` and `admin` are owner-only). There is one
  owner; the admin API issues the other tokens. Push devices are bound to the
  token that registered them. Executors: ha-bridge (`home` queue, execute),
  ha-control (`control`), ha-scenario (`scenario`); voice-proxy consumes the
  announcement queues. No second executor runs on the same schedules.
- Contract: `packages/proto/home/v1`; Connect JSON/binary and gRPC-Web over
  HTTP/1.1, no gRPC over h2c.
- Native scenarios: `projects/home/kubernetes/scheduler/scenarios/`.
- Android `dev.proflyder.home` (`projects/mobile/android`). The tabs, settings
  rows, quick tiles and actions follow the token's modules from `GET /v1/me`; on
  `403 module_forbidden` the client refreshes `/v1/me` and shows a localised
  "no access". The Secrets screen (`secrets`, owner only) talks to
  secrets-gateway through Traefik `secrets.<domain>` with device biometrics per
  process session, a step-up signature of the phone key (5 minutes for viewing,
  a signature per update/rollback/delete) and one-time code enrollment; values
  auto-mask and the clipboard clears after 30 s, `FLAG_SECURE` is set, and the
  client is excluded from network inspectors. Issued token plaintext is shown
  once and never reaches network inspectors. Addresses and timeouts come from
  Firebase Remote Config `home_connection` (`schedulerBaseUrl`,
  `controlBaseUrl`, `intercomBaseUrl`, `secretsBaseUrl`); distribution is
  Firebase App Distribution from CI. Live acceptance of most screens is not done
  (`PENDING.md`).

## Other services

- currency-bot (`solutions/currency-bot`): namespace `currency-bot`, a rates
  backend without its own bot. It sends threshold alerts to the rates channel
  with the personal assistant's bot token (`sendMessage` only); API at
  `currency.home.<domain>`. The personal assistant answers rate questions,
  `/rates [day|week|month]` and `/currency_check` through the mcp-gateway
  `currency_*` tools. No VPS runs services.
- mcp-gateway (`solutions/mcp-gateway`): groups `infra.*`, `bb.*`, `time`,
  `phone`, `currency`, voice routes `/v1/voice/*`, app APIs `/v1/system/*` and
  `/v1/chat/*`. The bb bridge is an SSH forced command to CT 103.
- phone-push (`solutions/phone-push`): FCM HTTP v1; the scheduler stores phones.
- secrets-gateway (`solutions/secrets-gateway`): owner-only app secrets API over
  OpenBao KV v2 (role and audience `secrets-gateway`), module `secrets`, step-up
  by an EC P-256 phone key signature (one-time code enrollment with Google key
  attestation, used nonces on a PVC), audit to the log and phone-push; it never
  stores or logs values. Catalogue and deny list come from a ConfigMap; `readyz`
  checks OpenBao.
- The app chat is an mcp-gateway proxy `/v1/chat/*` to the agent-host instance
  from `assistants.yaml`; the panel is `/v1/assistant/*`.

## Backups

- Tiers: vzdump (node SSD), HA backup, offsite (K3s timer at 04:45, restic to
  Google Drive `rclone:gdrive:home-offsite-v2`, client-side encryption).
  Offsite contents: OpenBao raft snapshot, scheduler and currency-bot SQLite,
  the ha-bridge ledger, the HA backup, `bb server export`. The seal key,
  recovery keys and the restic password are not in the archive. Restore:
  `REBUILD.md`, `OPERATIONS.md`.

## Limits

- One K3s node, no HA control plane or distributed storage.
- No public HA, Grafana or OpenBao; LAN/VPN only.
- No verified disaster restore on clean hardware.
- The station is a single unit with no factory or recovery image.
