# Secrets: where they live

Every secret lives only in OpenBao (KV v2, mount `secret`) at
`https://vault.<home-domain>/` (LAN/VPN). Git holds only names: the machine
catalogue `platform/workstation/catalog.json`, mirrored by the table below
(`platform/workstation/test_workstation.py` checks that every catalogue path
appears here). Values are never published.

- `secret/k8s/<ns>/<name>`: application Secrets; ESO creates the Kubernetes
  Secret.
- `secret/ci/<name>`: CI through GitHub OIDC.
- `secret/infra/<group>/<name>`: owner and agent access (operator token).

Workstation access: `docs/WORKSTATION.md`. `mise run secrets:login` gives the
machine a periodic operator token (policy `operator-kv`: read/write
`secret/{ci,k8s,infra}/*`, no delete). Scripts get secrets through
`mise run admin:*` (fnox profile per script); `mise run secrets:check` compares
the catalogue and the `fnox.toml` references with OpenBao. OpenBao recovery
keys and the static seal key are held only by the owner (Bitwarden
`Home recovery`, Vaultwarden `openbao:bootstrap`). The whole KV is copied to
Vaultwarden by `mise run vault:sync`.

Writes: GET, merge, POST with `options.cas` (PATCH is denied to the admin
policy). A new path goes straight to OpenBao and gets a catalogue entry and a
row here.

## Paths

| Path | What | Read by |
|---|---|---|
| `ci/android-distribute` | Android: APK release signing key, passwords, alias and certificate; Firebase App Distribution | CI android-distribute + android-cleanup (OIDC) |
| `ci/test` | smoke probe, not secret | owner (negative-path check) |
| `infra/backup/ha` | HA backup encryption key | owner (restore) |
| `infra/backup/offsite` | restic offsite: env, password, rclone/GDrive OAuth, HA token | owner (offsite install/restore) |
| `infra/backup/t3-threads` | receiver of T3 thread copies: `sender_public_key` (SSH, from `hub backup init`), `allowed_from` (sshd `from=` list); no secret | owner (T3 backup install) |
| `infra/certs/station-tls` | station TLS: eMudhra CA, quasar leaf and legacy MITM keys | owner |
| `infra/cloudflare/currency-bot-tunnel` | Cloudflare tunnel API token and tunnel metadata | owner |
| `infra/cloudflare/vpn-dns` | Cloudflare DNS token (home records, OpenBao/Vaultwarden deploy) | owner deploy scripts |
| `infra/cloudflare/workers` | Cloudflare Workers/KV token and heartbeat Worker env | owner deploy scripts |
| `infra/currency-bot/vps` | legacy VPS env of the currency bot | owner (legacy) |
| `infra/docs/network` | private network map and station identifiers (secrets/NETWORK.md) | secrets:pull |
| `infra/komp/wakegrant` | wakegrant env for the Windows PC | owner deploy scripts |
| `infra/kubernetes/admin` | admin kubeconfigs of K3s (current and stale) | owner deploy scripts |
| `infra/kubernetes/secret-dumps` | historical Kubernetes Secret dumps (2026-10-31, no helm releases) | owner (recovery) |
| `infra/kubernetes/values-private` | private Helm values and ingress env | owner deploy scripts |
| `infra/legacy/llm` | legacy v3rt3p LLM env | owner (legacy) |
| `infra/proxmox/terraform` | Proxmox API token, Terraform state/vars, install settings | owner (Terraform) |
| `infra/ssh/currency-bot-vps` | SSH to the currency bot VPS | secrets:pull |
| `infra/ssh/ha-addon` | SSH key of the HA SSH add-on | secrets:pull |
| `infra/ssh/komp` | SSH to the Windows PC (dev key) and its host key | secrets:pull |
| `infra/ssh/mcp-gateway-bb-dispatch` | public key of the MCP gateway bb dispatch key | owner |
| `infra/ssh/offsite-bb` | offsite pull key for the bb server export | owner (offsite install) |
| `infra/ssh/proxmox-admin` | SSH to PVE, K3s, HAOS: key, known_hosts, ~/.ssh/home-lab/config | secrets:pull |
| `infra/ssh/station` | SSH key for the station (root) | secrets:pull |
| `infra/ssh/wsl` | SSH key for WSL on the Windows PC | secrets:pull |
| `infra/station/access` | station emergency root password, BLE recovery token, Wi-Fi profiles | owner |
| `infra/station/pulsar-backup-keys` | API/sendspin keys from old station backups | owner (recovery) |
| `infra/station/retired-dpp` | archive of the removed DPP/QR provisioning | owner (recovery) |
| `infra/test` | smoke probe, not secret | operator token check |
| `infra/vaultwarden/admin` | Vaultwarden /admin password | owner |
| `infra/vpn/client-ca` | ocserv client CA (key, cert, CRL, OpenSSL dir) | owner (vpncerts.py) |
| `infra/vpn/clients/ci-android` | VPN client certificate for CI android-distribute (Environment `Android`) | owner |
| `infra/vpn/clients/owner-phone` | VPN client certificate of the owner's phone | owner |
| `infra/vpn/owner` | owner VPN login: password, TOTP seed and QR | owner |
| `infra/vpn/wireguard` | WireGuard server key on CT 102 (`private_key`, `public_key`, `address`, `listen_port`) | owner (`install-wireguard.sh`) |
| `k8s/agent-hub/relay-key` | TLS key of the agent hub relay: `private_key_pem` (P-256, PKCS#8 PEM); guards pin its digest | ESO → agent-hub (`hub-relay`) |
| `k8s/agent-hub/relay-push` | bearer the agent hub relay presents to phone-push for signals of nodes: `token`; valid for that route only | ESO → agent-hub (`hub-relay`), home-assistant (`phone-push`) |
| `k8s/cert-manager/cloudflare-api-token` | Cloudflare DNS-01 token for the wildcard certificate | ESO → cert-manager |
| `k8s/currency-bot/cloudflared-tunnel` | Cloudflare Tunnel token (public Nexus route) | ESO → currency-bot |
| `k8s/currency-bot/currency-bot` | currency bot `API_TOKEN` (also mcp-gateway currency tools) and `CHAT_ID` of the rates channel; `BOT_TOKEN` and `WEBHOOK_SECRET` are unused | ESO → currency-bot, home-assistant (`mcp-gateway-currency`) |
| `k8s/flux-system/git-deploy-key` | Flux GitRepository read-only deploy key and pinned github.com host key | ESO → flux-system (GitRepository) |
| `k8s/flux-system/git-deploy-key-write` | Flux image automation deploy key with write access (`identity`, `known_hosts`), pushes only `deploy/home-apps` | ESO → flux-system (`flux-pins-write`) |
| `k8s/flux-system/receiver-token` | token of the Flux Receiver `deploy-now` (field `token`) | ESO → flux-system (`flux-receiver-token`) |
| `k8s/home-assistant/station-updater` | station updater: `ha_token`, `entity_id`, `motion_allow` | ESO → home-assistant (`station-updater`) |
| `k8s/flux-system/app-settings` | non-secret app env for Flux postBuild (`PVE_IP`, `HAOS_IP`, `STATION_IP`, `VPN_CT_IP`, `BB_CT_IP`, NodePorts, `HA_URL`, bb project/thread ids; `CURRENCY_WEBHOOK_URL` is unused) | ESO → flux-system (`flux-app-settings`) |
| `k8s/flux-system/runtime-values` | runtime HelmRelease private values without tokens (node, storage, STT/TTS and exporter workloads) | ESO → flux-system (runtime-values, valuesFrom) |
| `k8s/flux-system/settings` | Flux deployment settings (`NEXUS_HOST`, `NEXUS_PUBLIC_HOST`, `NODE_LAN_IP`, `HOME_DOMAIN`, `LAN_CIDR`, `HAOS_ADDRESS`, `PVE_NODE_TARGET`) | ESO → flux-system (postBuild substitution) |
| `k8s/agent-host-work/api` | work agent-host API bearer key (key, 32+ random chars): API clients and the post-upgrade smoke | ESO → agent-host-work (SecretStore openbao, agent-host-api) |
| `k8s/agent-host-work/telegram` | work agent-host Telegram bot: token, owner_id (the single allowed numeric user id) | ESO → agent-host-work (SecretStore openbao, agent-host-telegram) |
| `k8s/agent-host-personal/api` | personal agent-host API bearer key (key, 32+ random chars): the smoke; the same value is copied to k8s/home-assistant/assistant-keys#personal | ESO → agent-host-personal (SecretStore openbao, agent-host-api) |
| `k8s/agent-host-personal/telegram` | personal agent-host Telegram bot: token, owner_id (the personal bot; consumed only after the cutover) | ESO → agent-host-personal (SecretStore openbao, agent-host-telegram) |
| `k8s/agent-host-personal/mcp` | personal agent-host MCP bearers: home_token (HA long-lived token), music_token (Music Assistant token), infra_token (mcp-gateway MCP token) | ESO → agent-host-personal (SecretStore openbao, agent-host-mcp) |
| `k8s/agent-host-work/workspace` | work agent-host workspace git repository: url (HTTPS, no credentials), token (read-only, used only through the git askpass helper) | ESO → agent-host-work (SecretStore openbao, agent-host-workspace) |
| `k8s/agent-host-work/mcp-env` | work agent-host MCP header values: any KEY → value map, referenced by name from the workspace overlay headers; passed only to the CLI process | ESO → agent-host-work (SecretStore openbao, agent-host-mcp-env, mounted as files) |
| `k8s/agent-host-work/bb-ssh` | work agent-host bb bridge client: id_ed25519 (key bound to bb-dispatch --client agent-host-work), known_hosts (CT 103 host key) | ESO → agent-host-work (SecretStore openbao, agent-host-bb-ssh) |
| `k8s/agent-host-personal/bb-ssh` | personal agent-host bb bridge client: id_ed25519 (key bound to bb-dispatch --client agent-host-personal), known_hosts (CT 103 host key) | ESO → agent-host-personal (SecretStore openbao, agent-host-bb-ssh) |
| `k8s/home-assistant/assistant-keys` | agent-host API keys for the callers in home-assistant: work, personal (copies of k8s/agent-host-*/api#key) | ESO → home-assistant (assistant-keys: voice-proxy upstream table, mcp-gateway assistant directory) |
| `k8s/home-assistant/assistant-telegram` | personal assistant bot token and owner chat id for senders: token, owner_id (copy of k8s/agent-host-personal/telegram); token also sends currency-bot alerts | ESO → home-assistant (mcp-gateway-telegram), currency-bot (currency-bot-telegram) |
| `k8s/home-assistant/ha-bridge-ha` | HA long-lived token for ha-bridge | ESO → home-assistant |
| `k8s/home-assistant/ha-service-token` | HA long-lived token for the voice-proxy profile reads and announcements and for ha-config-sync | ESO → home-assistant (ha-service-token, ha-config-sync) |
| `k8s/home-assistant/ha-config-sync` | HAOS forced-command agent key and pinned host key for ha-config-sync | ESO → home-assistant |
| `k8s/home-assistant/chat-alerts` | bearer of the Alertmanager webhook into the app chat (mcp-gateway `/v1/chat/alerts`) | ESO → home-assistant (`mcp-gateway-chat-alerts`), monitoring (`alertmanager-telegram`) |
| `k8s/home-assistant/intercom` | intercom signaling: station device token; phones use their app token | ESO → home-assistant |
| `k8s/home-assistant/mcp-gateway-auth` | MCP gateway bearer | ESO → home-assistant |
| `k8s/home-assistant/mcp-gateway-bb-ssh` | SSH key + known_hosts for bb dispatch from the MCP gateway | ESO → home-assistant |
| `k8s/home-assistant/mcp-gateway-voice` | voice tool bearer of the MCP gateway | ESO → home-assistant |
| `k8s/home-assistant/phone-push` | FCM service account (Firebase Cloud Messaging API Admin) for phone-push | ESO → home-assistant |
| `k8s/home-assistant/scheduler-auth` | app access tokens seed (app_tokens, sha256 only), legacy token (mama), service_token (with transient service_token_previous), WireGuard peer-sync bearer (vpn_sync_token) and VPN profile settings (vpn.json) | ESO → home-assistant |
| `k8s/home-assistant/secrets-gateway` | legacy secrets-gateway TOTP secret; unused after the device-key migration, safe to delete | none |
| `k8s/home-assistant/secrets-gateway-device` | device-bound step-up key, device id and one-time enrollment code hash (hidden from the API); managed by admin:secrets-device-enroll | secrets-gateway |
| `k8s/home-assistant/wakegrant` | wakegrant issuer token and per-machine keys | ESO → home-assistant |
| `k8s/monitoring/grafana-admin` | Grafana admin login | ESO → monitoring |
| `k8s/monitoring/heartbeat` | dead-man switch Worker URL and token | ESO → monitoring |
| `k8s/monitoring/pve-exporter` | read-only Proxmox API token (pve-exporter@pve!dashboard, PVEAuditor) for prometheus-pve-exporter | ESO → monitoring |
| `k8s/nexus/nexus-secrets` | Nexus admin password and read-only `ci-reader` password | ESO → nexus (init container, provisioning Job) |
| `k8s/test` | smoke probe, not secret | Kubernetes auth smoke |
| `k8s/vaultwarden/vaultwarden-admin` | Argon2id hash of the Vaultwarden /admin token | ESO → vaultwarden |

### Work agent-host isolation

`secret/k8s/agent-host-{work,personal}/*` is readable only by the Kubernetes
auth roles `agent-host-<instance>-eso` (ServiceAccount
`agent-host-work/agent-host-secrets`, policy `agent-host-work-eso`, `read`
without `list`). The shared ESO role (`k8s-read`) and secrets-gateway get
`deny` on this path; `ClusterSecretStore openbao` does not serve the
`agent-host-work` namespace (`spec.conditions`). Code:
`projects/home/kubernetes/openbao/configure.py`
(`ISOLATED_AGENT_HOST_INSTANCES`). The owner writes these secrets
(`operator-kv`); steps in
[`projects/home/kubernetes/agent-host/README.md`](../projects/home/kubernetes/agent-host/README.md).
The CLI agent's credentials are not in OpenBao: the owner logs in normally
(`agent-host login` in the pod) and the CLI stores and refreshes them on the
instance PVC.

`ci/android-distribute` fields: `signing_keystore_b64` (base64 PKCS12),
`signing_store_password`, `signing_key_password`, `signing_key_alias`,
`signing_cert_sha256` (mandatory expected fingerprint) and
`firebase_service_account_json_b64`, base64 on one line because `vault-action`
masks each line of a multi-line value separately. `google-services.json` is not
secret; it comes from the repository variable `GOOGLE_SERVICES_JSON_B64`.
Locally use the fnox profile `android` (`mise run admin:android-distribute`) or
`mise run secrets:file android/<name>`. Procedure: Android README, Signing.

## Host access

Addresses and user names are in `secrets/NETWORK.md` (private copy of
`infra/docs/network`); keys are in `~/.ssh/home-lab/` after
`mise run secrets:pull` (file list: `pull` in `catalog.json`). Do not try keys
blindly: Windows OpenSSH drops connections after a few failed attempts.

| Host | How | Key (OpenBao) |
|---|---|---|
| PVE, K3s, HAOS | `ssh -F ~/.ssh/home-lab/config pve\|k3s\|haos` | `infra/ssh/proxmox-admin` |
| Windows PC | `ssh -i ~/.ssh/home-lab/dev_ed25519 -o UserKnownHostsFile=~/.ssh/home-lab/known_hosts_komp <user>@<komp-ip>`; key `komp-dev-mac`, admin, no forced command; PowerShell via `-EncodedCommand` | `infra/ssh/komp#dev_ed25519` |
| Windows PC from HA | only the words `komp-power.ps1` allows (forced command) | `infra/ssh/komp#komp_ed25519` |
| Station | `ssh -i ~/.ssh/home-lab/station_ed25519 root@<station-ip>` | `infra/ssh/station` |
| WSL on the PC | `~/.ssh/home-lab/wsl_ed25519` | `infra/ssh/wsl` |

`<user>`, `<komp-ip>`, `<station-ip>` come from `secrets/NETWORK.md`.
