# Security: policy and risks

Facts: `STATE.md`; network and port access: `NETWORK.md`; OpenBao paths:
`SECRETS.md`. The private-data registry is at the end of this page.

## Boundaries

- The lab serves only our own devices on our own network.
- Never publish `secrets/`, keys, archives, HA auth or logs with tokens.
- Never forward HA, MA, ADB or Zigbee to the internet.
- Public access is the self-hosted VPN (WireGuard, ocserv) and two routes of the
  Cloudflare Tunnel: Nexus's read-only `/repository/*` and the Flux Receiver
  `/hook/<sha256>`; nothing else. Route list: `NETWORK.md`.
- Station: `8099` needs a bearer token; `9101` admits only the Prometheus
  address; `8929` (music features, no auth) admits only the K3s node
  (`PULSAR_MOTION_ALLOW`); ADB root has no password; SSH root accepts a
  password. All of these are LAN-only.
- The router forwards only the VPN ports; `22`, `80`, `8006`, `8443` are closed
  from WAN.

## VPN

- ocserv in CT 102: TLS 1.2+, no compression, `isolate-workers`, built-in ban,
  `max-same-clients = 10` per user, SSH to the CT from LAN only.
- Two login methods: password plus TOTP (the main fallback) and a client
  certificate from a private CA (no password or OTP). Certificate is
  `auth = "certificate"`, password plus TOTP is `enable-auth = "plain[...]"`.
- The CA private key (RSA 4096, 10 years) lives only in OpenBao
  (`infra/vpn/client-ca`); the CT gets only `client-ca.pem` and `client-ca.crl`.
  Client certificates: RSA 2048, 2 years, EKU clientAuth, CN is the user.
- Revocation: `vpncerts.py revoke` updates the CRL, puts it on the CT and
  reloads ocserv.
- Profiles `lan` (home LAN only) and `full`; the group comes from the
  certificate OU (`cert-group-oid`), default `lan`.
- The `ci` group for GitHub Actions is isolated: pool `10.77.1.0/24`, a route to
  K3s only, no DNS; nftables `forward` allows only `tcp/443` and drops the
  rest. The K3s API, SSH, PVE, the station and other LAN addresses are
  unreachable. Only the certificate
  `ci-android` (`android-distribute`) uses it.
- The server certificate is a public Let's Encrypt one renewed by certbot
  (DNS-01 Cloudflare).

## Cloudflare Tunnel

- The tunnel only connects outward and adds no router ports. Routes:
  `NETWORK.md`. It gives no access to HA, APIs, Grafana, OpenBao, the K3s API
  or the Nexus admin.
- `TUNNEL_TOKEN` comes only from OpenBao `k8s/currency-bot/cloudflared-tunnel`
  through ESO Secret `cloudflared-tunnel`; the Cloudflare API token and tunnel
  metadata are in `infra/cloudflare/currency-bot-tunnel`. Never log tokens.
- A NetworkPolicy limits `cloudflared` egress to Nexus and the Flux receiver.

## Station egress guard

- Allowed: LAN, loopback, DHCP, multicast, Google NTP and `tcp/443` to GitHub's
  public IPv4 ranges (updater, `ALLOW_GITHUB=1`); other public WAN is `DROP`;
  Yandex has a separate block.
- The private LAN is trusted; narrow the allowlist for a strict mode.
- Removing the guard does not remove the Yandex block or the OTA block.

## Secrets

- `secrets/` is 700, files 600. Passwords, keys and certificates live only in
  OpenBao (`SECRETS.md`); locally only `secrets/openbao/{addr,operator.token}`,
  `~/.ssh/home-lab/` and `secrets/NETWORK.md` (copy of
  `secret/infra/docs/network`).
- agent-host secrets come from the instance's namespaced SecretStore; the CLI
  login lives on the instance PVC.
- On the station: BLE token `/data/quasar/ble-gateway/token`, HTTP control
  token `/data/quasar/ble-gateway/control-token`; the HA token is in
  `secrets.yaml`.
- The MOK private key on PVE is root-only; without it DKMS Wi-Fi does not load.
- Never commit, sync unencrypted or print secrets in chat.

## Vaultwarden

- `https://passwords.<home-suffix>/`, LAN/VPN only (`home-allowlist`).
- Registration closed; the owner logs in with the master password and account
  2FA. The vault is encrypted on the client; the server sees ciphertext only.
- `/admin` is on; the pod holds only the Argon2id hash of the token, the
  password is in OpenBao `secret/infra/vaultwarden/admin`.
- NetworkPolicy: ingress only from the node/LAN on 8080, egress only DNS, so the
  server cannot send anything out.

## OpenBao

- UI/API at `https://vault.<home-suffix>/`, LAN/VPN only through Traefik and
  `home-allowlist`; the in-cluster listener has no TLS.
- Auto-unseal uses the built-in `static` seal: a 32-byte key in Secret
  `openbao-seal` on the same node as the raft data. This trades security for
  unattended reboots: compromising the node gives both the key and the data. The
  key is not in snapshots. The owner accepted the risk and no KMS is planned;
  the offsite backup stores the key and raft snapshots separately.
- Recovery keys (5 shares, any 3 suffice) and the seal key are with the owner in Bitwarden
  (`Home recovery`) and Vaultwarden (`openbao:bootstrap`), not on disk. The root
  token was revoked after bootstrap; a new one needs `generate-root` with
  recovery keys.
- Humans: `userpass` with mandatory TOTP (enforced on `auth/userpass`), policy
  `admin` with `sys/seal`, `sys/step-down`, `sys/raw/*`, `sys/replication/*`,
  `sys/rotate`, `sys/rekey*` denied.
- Operator automation (agents on the owner's machines): an orphan periodic
  token (30 days, renewed on use) with policy `operator-kv`, which allows only
  create/read/update/patch on KV `secret/{ci,k8s,infra}/*`, no delete/destroy,
  `sys/*`, auth or policies. A compromised workstation can read and change those
  secrets; the owner accepted that risk. Revoke with `bao token revoke` or the
  UI.
- CI: `jwt` mount `github`, GitHub OIDC only, no static tokens. Issuer
  `https://token.actions.githubusercontent.com`, audience is the OpenBao
  address, TTL 10/15 minutes. Roles: `android-distribute`
  (Environment `Android` on PRs, policy `ci-android`, only
  `secret/ci/android-distribute`), `android-cleanup` (same policy, daily App
  Distribution cleanup from `develop`) and `android-release` (manual release).
  Flux applies home services; CI never reads OpenBao for them.
- Pods: `kubernetes` auth through TokenReview (`system:auth-delegator` on SA
  `openbao`); policy `k8s-read` reads only `secret/k8s/*`. Role
  `external-secrets` is used by ESO.
- Role `secrets-gateway` (SA and audience `secrets-gateway`, namespace
  `home-assistant`) gives the app secrets service read/update/delete on
  `secret/data/*` (delete is a soft delete of a version) and read/list on
  `secret/metadata/*`. Destroy, metadata delete, undelete and sys/auth/identity
  are denied. By the owner's choice the phone reaches the whole catalogue except
  the core: `openbao/*`, `infra/vpn/client-ca`, `k8s/flux-system/*`,
  `k8s/home-assistant/scheduler-auth`, `k8s/home-assistant/secrets-gateway`. The
  list is shared by code and policy (`manifests/deny.json` to `policy.hcl`).
  Root and operator tokens never reach the pod.
- Step-up is a signature by an EC P-256 key in the Android Keystore. The public
  key, device id and the one-time code hash are in
  `secret/k8s/home-assistant/secrets-gateway-device`, hidden from the HTTP API.
  `admin:secrets-device-enroll` creates a 15-minute code in a 0600 file;
  `--revoke` removes the key; the service reads the key on every request. The
  key attestation chain must end at pinned Google Hardware Attestation roots,
  with matching challenge/nonce, TEE/StrongBox and public key; verified boot
  must be `VERIFIED` with `deviceLocked=true`, otherwise enrollment fails.
- Audit goes to the declarative `stdout/` device; kubelet rotates the log and
  Alloy ships it to Loki (7 days). Values are HMAC-hashed but request paths and
  metadata are visible, so Loki is LAN/VPN only.
- Backup: raft snapshot to a local PV, nightly vzdump to a separate SSD, and an
  encrypted offsite copy (restic to Google Drive). The auto-unseal key and
  recovery keys are not in the offsite archive. Restore drill: `REBUILD.md`.
- App secrets live in `secret/k8s/*`; ESO creates the Kubernetes Secrets and
  overwrites manual edits.
- Not migrated to OpenBao: `openbao-seal` (needed before OpenBao starts), helm
  release Secrets, SA token Secrets, cert-manager TLS, controller internals.

## HA, MCP, LLM

- MCP tokens have minimal rights; dangerous actions need confirmation.
- The assistant sees recognised text; use a local model for privacy.
- The assistant owns no alarm or timer state; local commands must work when it
  is down.
- The MA MCP server is experimental; full access is enabled deliberately.
- bb is not published: its API listens on loopback on CT 103 and is reached
  only through the `home-dispatcher` plugin (plugin token plus HMAC) behind an
  SSH forced command with its own key and pinned `known_hosts`. The token and
  HMAC stay on the CT; the gateway never sees the plugin key and gets no shell.
  The plugin route through bb Connect is closed (401).
- The voice profile (personal/work) is switched only by hand and read from HA
  as the source of truth; a read error is a refusal, not a guess. In the work
  profile free speech never goes to the personal instance (fail-closed). The
  personal instance and `agent_status` see only personal projects; work projects
  look the same as non-existent ones.
- On the agent hub each agent-host instance has its own channel key (mode 0600 on
  its volume) and the role `assistant`. The owner opens its access in Home and it
  lasts until revoked. The node keeps a separate list of targets for each client,
  which holds the split between personal and work projects. An instance sees only
  its own targets and tasks and has no call that approves or answers for the
  owner. The locked work instance starts only `agents.target`.
- Speech text is not logged by voice-proxy or the gateway (only route, profile,
  thread id and length); bb dispatcher prompts and message texts are not logged.
- The wallpaper HUD (`GET /v1/system/hud` in mcp-gateway) is read-only. The
  wallpaper gets its own app token with only the `system` module, revocable
  without touching the phone. The token sits in plain text in the Wallpaper
  Engine properties in the PC user profile; it only reads a summary. The
  response has no IPs or secrets. CORS `*` applies only to this path, there are
  no cookies, and the preflight neither checks the token nor returns data. The
  weather location is set in the wallpaper properties and never reaches Git;
  without it the gateway geolocates its external IP through `ipwho.is`, and
  Open-Meteo gets only coordinates rounded to 0.01°.

## Secure Boot and host

- Secure Boot is on; the Wi-Fi DKMS module is signed with the MOK.
- The Secure Boot PK is still `DO NOT TRUST - AMI Test PK`; change it only with
  physical access and a plan.
- `labuser` with sudo NOPASSWD is root-equivalent; remove it if more people get
  access.
- CI has no SSH, root, kubeconfig or K3s API access; Flux applies in-cluster.
- Images are immutable and addressed by digest. GHCR packages must be public
  (pull without a secret); push uses the job-scoped `GITHUB_TOKEN` with
  `packages: write` only in the image-building jobs (unit/native). Only Flux
  image automation writes the pins branch, with its own deploy key; CI has only
  `contents: read` there.
- The `Station` Environment secrets (VPN p12 and password, `OPENBAO_ADDR`,
  `OPENBAO_ROLE`) are uploaded by hand with `gh` and are not in Git. CI needs no
  HA or scheduler tokens.

## Logs and publication

- Stack and station logs can contain IPs, SSIDs, device ids and URLs.
- Before publishing: `mise run test`, the private-data registry below, and a
  check of the whole Git history, not only HEAD.
- Public docs use `192.0.2.x`; real values live only in `secrets/`.

## Updates and recovery

- OTA on the station is blocked: `updatesd` removed, `ota_script.pub` replaced,
  `device_ota_update.sh` a no-op. The OTA block is not hardware protection.
- A factory reset wipes `/data`, root, SSH, guard and the OTA block; there is no
  verified Midi recovery image and no saved raw boot/recovery.

## Do not

- Run Mini 2/Light downgrade or rollback tools (private archive
  `archive/legacy/mini2/`) on the Midi.
- Change `ota_script.pub` while an update is still wanted.
- Run the p2p0 experiment while the network works.
- Run `setenforce 0`, leave rootfs `rw` or run `curl | sh`.
- Expose `31116` to the LAN: the stock `quasar-server` API has no auth. The
  stock stack is stopped now (Pulsar runs); close the port if it ever returns.

## Private data

Where private data lives (no values here). All secrets are in OpenBao:
`secret/k8s/*` (ESO), `secret/ci/*` (CI), `secret/infra/*` (owner access: SSH
keys, CA, VPN, backup passwords, admin kubeconfig, Terraform, station Wi-Fi and
BLE). A file a local script needs comes from fnox through `mise run admin:*` as
a temporary file; by hand use `mise run secrets:file` / `secrets:clean`.

### High risk

| Path | What | Why |
|---|---|---|
| `secrets/NETWORK.md` | real LAN IPs, ports, VPN/HTTPS | network map |
| `secrets/openbao/` | operator token, address, TOTP method id | persistent KV access for agents |
| `secrets/local/secrets-gateway/` | one-time phone enrollment codes (0600, 15 minutes) | secret access until the code expires |
| `~/.ssh/home-lab/` | PVE/K3s/HAOS, Windows PC, VPS keys and known_hosts | working SSH; copies in `secret/infra/ssh/*` |
| `local-data/local/backups/`, `local-data/proxmox-install/*.tar*` | station, HA, Wi-Fi backups | old tokens and keys inside |
| `/data/quasar/ble-gateway/token`, `control-token` | BLE and HTTP control tokens | Wi-Fi change, gateway control |
| `/var/lib/shim-signed/mok/MOK.priv` on PVE | MOK private key | DKMS under Secure Boot |
| `/data/cli-config` on the agent-host PVC | assistant CLI login | access to the LLM subscription |

### Medium risk

| Path | What | Why |
|---|---|---|
| `local-data/local/logs/`, `archive/logs/` | status, diagnostics | IPs, URLs, sometimes tokens |
| `local-data/local/artifacts/` | archives, pcaps, firmware | metadata and keys inside |
| `local-data/local/snapshots/` | station and project snapshots | network and configs |
| `projects/station/configs/*.env` | station env | IPs, URLs, maybe keys |
| `artifacts/firmware/*.zip` | Station 2 firmware | legal risk, brick risk |
| `artifacts/alice-mitm-*`, `artifacts/prior-session/` | bootstrap kit, session transcript | keys and secrets inside |

Low risk: `projects/station/configs/*.crt` (public certificates),
`artifacts/ssh/dropbear*` (binaries, not keys).

### Rules

1. Never publish `secrets/`, backups, `artifacts/prior-session` or
   `archive/legacy/**/certs/*.key`.
2. Docs and chats name variables, never values.
3. Offsite is only an encrypted archive with its own password.
4. After a leak rotate SSH/ADB/BLE/LLM/VPN and revoke HA tokens.
5. Change an app secret in `secret/k8s/<ns>/<name>` and run the ESO
   `force-sync`.
