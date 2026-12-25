# Network: public map

An anonymised description of the home network, ports and remote access; safe
to publish. Every address here is an example from the documentation range
`192.0.2.0/24` (RFC 5737). The real map with LAN IPs, VPN/HTTPS names and exact
firewall sources is the private `secrets/NETWORK.md`. Current versions:
`STATE.md`.

## Layout

```text
Internet
   │
   ├── Cloudflare Tunnel ──► K3s cloudflared
   │        public only: ci-nexus.<public-zone>/repository/* (Nexus, read-only) and /hook/<sha> (Flux Receiver)
   │
   └── router / gateway / DNS       192.0.2.1
          │
          └── LAN 192.0.2.0/24, flat L2, no VLANs
                 │
                 ├── Proxmox VE host               192.0.2.26
                 │      vmbr0, Wi-Fi 4addr / Ethernet
                 │      ├── VM 100  HAOS          192.0.2.28
                 │      ├── VM 101  Ubuntu/K3s    192.0.2.27
                 │      ├── CT 102  vpn           192.0.2.29   ocserv, WireGuard
                 │      └── CT 103  bb            192.0.2.30   bb server, outbound Connect
                 │
                 ├── Station Midi                 192.0.2.13   Pulsar, ESPHome, Sendspin
                 └── Mac (DHCP, not fixed)        192.0.2.11
```

HAOS and K3s use static addresses inside the guest; the router also reserves
the Proxmox, VM and station addresses. The network is flat, with no guest or
IoT VLANs. The Proxmox host keeps L2 over a Wi-Fi 4-address/WDS uplink;
`home-uplink` picks Ethernet when it has carrier, otherwise Wi-Fi, never both.
VM addresses do not change and there is no NAT. The Wi-Fi profile is private.

`22222/tcp` on HAOS is the host SSH (dropbear), not an add-on. The
ha-config-sync key is accepted only as
`restrict,command="HA_CONFIG_AGENT_ALLOWED_FROM=<K3s node> /mnt/data/ha-config-sync/agent.sh"`.
dropbear cannot restrict by address in authorized_keys, so the agent checks
the source.

## Ports

Exact firewall rules and source addresses are only in the private map.

### Proxmox host

| Port | Purpose | Access |
|---|---|---|
| `22/tcp` | SSH | LAN |
| `8006/tcp` | PVE web UI, HTTPS | LAN |
| `3128/tcp` | SPICE proxy | LAN |
| `111/tcp,udp` | rpcbind | LAN, not a management path |

### HAOS

| Port | Purpose | Access |
|---|---|---|
| `8123/tcp` | Home Assistant | LAN |
| `8095/tcp` | Music Assistant UI/API | LAN |
| `8097/tcp` | MA stream | LAN |
| `8927/tcp` | MA Sendspin | LAN |
| `5580/tcp` | Matter Server | loopback inside HAOS only |
| `22222/tcp` | HAOS host SSH (dropbear) for ha-config-sync | LAN, K3s node only, forced-command key |

### K3s VM

| Port | Purpose | Access |
|---|---|---|
| `22/tcp` | SSH | LAN |
| `80/tcp` | Traefik, redirect to HTTPS | LAN/VPN, IP allow-list |
| `443/tcp` | Traefik, TLS for `*.home.example.com` | LAN/VPN, IP allow-list |
| `30300/tcp` | Grafana NodePort | LAN, login required |
| `30098/tcp` | scheduler NodePort (`SCHEDULER_NODE_PORT`) | LAN/VPN, Bearer, nft LAN/pod allow-list |
| `30099/tcp` | ha-control NodePort (`CONTROL_NODE_PORT`) | LAN/VPN, Bearer, nft LAN/pod allow-list |
| `30130/tcp` | wakegrant NodePort (`WAKE_GRANT_NODE_PORT`) | LAN |
| `30100/tcp` | currency-bot API NodePort | LAN, Bearer, nft LAN/pod allow-list |
| `30097/tcp` | intercom signalling NodePort (emergency path) | LAN/VPN, Bearer, nft LAN/pod allow-list |
| `30143/tcp` | agent hub, guards of nodes (`HUB_GUARD_NODE_PORT`); closed, relay switched off | LAN/VPN, TLS with pinned key, nft LAN allow-list |
| `30144/tcp` | agent hub, clients (`HUB_CLIENT_NODE_PORT`); closed, relay switched off | LAN/VPN, TLS to the node, nft LAN allow-list |
| `10200/tcp` | Piper TTS | LAN/HA |
| `10300/tcp` | Whisper fallback | LAN/HA, agent-host (fallback for chat voice messages) |
| `10305/tcp` | GigaAM STT | LAN/HA, agent-host (chat voice messages) |
| `8643/tcp` | voice-proxy | HAOS/K3s/loopback only |
| `6443/tcp` | K3s API | localhost/pod/node, not plain LAN |
| `10250/tcp` | kubelet | localhost/pod/node, not plain LAN |
| `9100/tcp` | node-exporter | not plain LAN |
| `9116/tcp` | runtime health exporter | not plain LAN |
| `8472/udp` | Flannel VXLAN | cluster only |

Administration goes through SSH and a local tunnel to the API
(`ssh -N -L 127.0.0.1:16443:127.0.0.1:6443 <user>@<K3S_IP>`), never by
publishing `6443` to the LAN.

### currency-bot

currency-bot has no inbound webhook; it sends alerts with an outbound
`sendMessage` using the assistant's bot token. Its API and `/metrics` on `:8080`
are reachable from mcp-gateway (`currency_*` tools), the cluster, the node, the
LAN CIDR through Traefik, and Prometheus. For the voice intent the same Service
is also a LAN-only NodePort (example `30100`; the real value is
`CURRENCY_BOT_NODE_PORT` in `secrets/home/currency-bot.env`). The host nftables
table `inet home_currency_bot` admits `LAN_CIDR` and the pod CIDR and drops IPv6
and other sources before kube-proxy DNAT. Requests still need the Bearer. From
outside the node the API is only `https://currency.home.example.com/api/*`
(LAN/VPN, Bearer); there is no public route.

### Nexus

Nexus listens on `8081` inside the cluster only. The UI and `/service/rest/*`
are at `https://nexus.home.example.com/` through Traefik with
`home-allowlist` (LAN/VPN). For CI the `home-k3s` tunnel publishes only
`ci-nexus.<public-zone>/repository/*` with the read-only `ci-reader` account;
other paths on the public name return 404. No router port is opened.

### VPN CT 102

| Port | Purpose | Access |
|---|---|---|
| `443/tcp` | ocserv, TLS/OpenConnect | LAN plus router forward |
| `443/udp` | ocserv, DTLS | LAN plus router forward |
| `51820/udp` | WireGuard `wg0`, pool `10.77.2.0/24` | LAN; router forward pending (`PENDING.md`) |
| `22/tcp` | SSH | LAN `192.0.2.0/24` only |

Inside the CT: pool `10.77.0.0/24`, nftables default `drop`, masquerade from
VPN to LAN/WAN. Profiles `lan`/`full`; the separate `ci` group gets pool
`10.77.1.0/24` and a route to K3s only. At most 10 concurrent sessions per
user. certbot renews the Let's Encrypt certificate for `vpn.example.com`
(DNS-01 Cloudflare).

### bb CT 103

| Port | Purpose | Access |
|---|---|---|
| public inbound | none | |
| `22/tcp` | SSH; forced command `bb-dispatch` for the bridge | LAN; from the cluster only mcp-gateway with a restricted key |
| `443/tcp` + DNS | outbound bb Connect and enrollment | egress from the CT |

The bb server listens on loopback inside the CT; remote access goes through the
outbound `bb connect` channel. The voice path opens no HTTP port on the CT:
`mcp-gateway` runs `ssh` to `CT 103:22` with its own ed25519 key, pinned
`known_hosts` and forced command `/usr/local/bin/bb-dispatch`, and the bridge
calls the `home-dispatcher` plugin's loopback route. The gateway's
NetworkPolicy allows egress only to `${BB_CT_IP}:22`. The plugin token and HMAC
secret stay on the CT.

### Station

| Port | Purpose | Access |
|---|---|---|
| `6053/tcp` | ESPHome/Pulsar API | LAN |
| `8928/tcp` | Sendspin | LAN |
| `8099/tcp` | HTTP control | LAN, bearer auth |
| `8929/tcp` | music feature stream (`pulsar-motion`) | LAN; only from the K3s node (`PULSAR_MOTION_ALLOW`), no auth |
| `9101/tcp` | Pulsar Prometheus metrics | LAN; only from the Prometheus address |
| `5555/tcp` | ADB | LAN |
| `22/tcp` | SSH | LAN |
| `6638/tcp` | Zigbee coordinator | closed/unused; no auth, never publish |

The egress guard closes public WAN and allows LAN, loopback, DHCP, multicast,
NTP and `tcp/443` to GitHub ranges for the updater (`ALLOW_GITHUB`,
`GITHUB_NETS` in `station-egress-guard.sh`). It is part of the voice design;
change it only with a separate Pulsar/HA check.

## HTTPS names (LAN/VPN)

Traefik (`hostNetwork`, `80/443` on the node) and cert-manager (ACME DNS-01
Cloudflare) issue and renew the wildcard `*.home.example.com`.

- A records `ha`, `grafana`, `alarms` (scheduler), `control` (ha-control),
  `currency`, `intercom`, `secrets` (secrets-gateway), `passwords`
  (Vaultwarden), `vault` (OpenBao), `nexus` point to `192.0.2.27`, DNS only
  (not proxied). `projects/home/kubernetes/cloudflare_dns.py` creates them by
  hand (Flux does not); `nexus` is in the Nexus README.
- `80` redirects to `443`; only LAN `192.0.2.0/24` (VPN arrives NATed from the
  CT), the pod CIDR and loopback are admitted.
- HA sees the node address `192.0.2.27` as the source; `trusted_proxies` is not
  widened.
- WebSockets (`/api/websocket`, Grafana `/api/live/ws`) pass through.
- The router does not forward `80/443`: names resolve to a private address and
  work only from LAN/VPN.
- `intercom` is long-lived HTTP/1.1 server streaming (`Watch`): the Traefik
  route sets `flushInterval: 100ms` and the `websecure` entrypoint
  `writeTimeout: 0s` / `idleTimeout: 1800s`, so frames are not buffered and the
  stream does not time out. NetworkPolicy `intercom-ingress` admits LAN/VPN
  (including the Traefik node in `hostNetwork`) and the pod CIDR.
- The VPN group `ci` routes only to `192.0.2.27`; nft `forward` allows only
  `tcp/443` to Traefik for HA and the OpenBao API for GitHub OIDC
  (`android-distribute`, `android-release`,
  `android-cleanup`). The old `6443` rule went away with the CI deploy.
- `control` `/v1/system/hud` is read by the Bulb wallpaper on the LAN PC: same
  allow-list, an app token with module `system`, CORS on that path only. For the
  HUD mcp-gateway TCP-probes ocserv (`VPN_CT_IP:443`) and the station motion
  port (`STATION_IP:8929`, allowed in `mcp-gateway-egress`) and fetches weather
  on outbound `443` (Open-Meteo, `ipwho.is`).
- Grafana requires login; anonymous access is off. Matter has no LAN UI; use
  the HA add-on ingress.

## Cloudflare Tunnel routes

The remotely managed tunnel `home-k3s` runs as Deployment `cloudflared` in
namespace `currency-bot` and only connects outward (`7844/udp` QUIC, `443/tcp`
fallback, DNS):

- `ci-nexus.<public-zone>` path `^/repository/` to
  `http://nexus.nexus.svc.cluster.local:8081`, read-only `ci-reader`.
- `ci-nexus.<public-zone>` path `^/hook/[0-9a-f]{64}$` to
  `http://webhook-receiver.flux-system.svc.cluster.local:80`, Flux Receiver
  `deploy-now`; the path is the sha256 of the token and can only trigger a
  reconcile.

Other paths return 404. Management and checks:
`projects/home/kubernetes/ingress/README.md`. Direct LAN addresses and
NodePorts remain the emergency path.

## Remote access

Remote access is the self-hosted VPN on CT 102: WireGuard (`51820/udp`, the
main path for the Home app) and ocserv (`443/tcp+udp`, fallback and CI). The
router forwards only the VPN ports.

ocserv is at `https://192.0.2.29/` from the LAN and `https://vpn.example.com/`
from outside. Client: Cisco Secure Client or OpenConnect; auth is password plus
TOTP (6 digits, 30 s) or a client certificate.

- TLS 1.2+, DTLS, no compression.
- Profiles `lan` (split tunnel to the home LAN only, DNS `192.0.2.1`) and
  `full` (all traffic through home); group `ci` is for GitHub Actions and
  reaches K3s only.
- With certificate login the client shows no group choice: the default is
  `lan`, and `full` is selected by a server address with the group suffix
  (`vpn.example.com/full`). On the phone that is a separate "Home full"
  connection with the same certificate.
- The CT does NAT; LAN devices need no routes.
- Failed attempts are banned; SSH to the CT is LAN-only.

## Access policy

- Admin interfaces are LAN or VPN only.
- `6443/10250/9100/9116/8472` are not published to the plain LAN.
- `8643` (voice-proxy) is reachable only from HAOS, K3s and loopback.
- `8123/8095/8099/6053/6638` are never forwarded to the internet; `9101` is
  LAN-only for Prometheus.
- Only the VPN ports (`443/tcp+udp`, `51820/udp`) enter from the internet.
  Public HTTP goes only through the outbound Cloudflare Tunnel.
- `6638` (Zigbee) has no auth; if it is ever enabled, never expose it.
- The bb server publishes no inbound ports.
- The station must never get public WAN.
- Secrets and real addresses live only in `secrets/`; public docs use examples
  and variable names.

## Checks

Substitute real addresses from the private map:

```bash
curl -fsS -o /dev/null -w 'HA %{http_code}\n' http://<HAOS_IP>:8123/
curl -fsS -o /dev/null -w 'Grafana %{http_code}\n' http://<K3S_IP>:30300/api/health
curl -fsS -o /dev/null -w 'MA %{http_code}\n' http://<HAOS_IP>:8095/
curl -fsS -o /dev/null -w 'HA https %{http_code}\n' https://ha.home.example.com/
curl -fsS -o /dev/null -w 'OpenBao %{http_code}\n' https://vault.home.example.com/v1/sys/health
```
