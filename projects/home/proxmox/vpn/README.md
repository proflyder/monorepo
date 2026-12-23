# Home VPN (ocserv + WireGuard, CT 102)

VPN server for reaching the home LAN from outside, in an unprivileged Debian 13
LXC on Proxmox. ocserv (OpenConnect / Cisco Secure Client) listens on
`443/tcp+udp` (DTLS) with password + TOTP or a client certificate. WireGuard
(`wg0`, `51820/udp`) runs next to it with peers from the scheduler. The server
certificate is Let's Encrypt via Cloudflare DNS-01; the self-signed pair
`selfsigned-{cert,key}.pem` is kept only for emergency rollback.

Real addresses and ports: `secrets/NETWORK.md`. Examples here use `192.0.2.x`.

| File | Purpose |
|---|---|
| `create-lxc.sh` | CT (1 vCPU / 512 MiB / 4 GiB), static IP, onboot, `/dev/net/tun`; checks the CTID/IP are free, does not change the host |
| `install-ocserv.sh` | ocserv, certificate, nftables (the single source of truth for the CT firewall, WireGuard and the `ci` group included), forwarding |
| `setup-certbot.sh` | certbot + dns-cloudflare, deploy hook into ocserv |
| `vpnusers.py` | user with password + TOTP, QR code |
| `vpncerts.py` | private CA and client certificates: `init-ca`, `issue`, `revoke`, `list` |
| `install-wireguard.sh` | `wg0`, server key, sync token, `wg-peer-sync` + timer |
| `wg-peer-sync.sh` | `GET /v1/vpn/peers` from the scheduler, validate, `wg syncconf` |

## Network

| Pool | Who | Routes |
|---|---|---|
| `10.77.0.0/24` | ocserv groups `lan` (default, split: LAN + router DNS) and `full` (default route) | NAT to the CT address |
| `10.77.1.0/24` | ocserv group `ci` (certificate with OU `ci` only) | one route `<k3s-node>/32`, no DNS; `forward` allows only `<k3s-node> tcp/443`, the rule sits before the general accept |
| `10.77.2.0/24` | WireGuard, server `10.77.2.1` | like `full` (or split, chosen by the app) |

ocserv: TLS 1.2+, no compression, `isolate-workers`, score-based bans,
`max-same-clients = 10`, `rate-limit-ms`. SSH into the CT only from the LAN;
the rest of INPUT is `drop`. The MSS clamp in the forward chain must come
before `accept`, otherwise clients keep a too large MTU.

## Install

From the Mac; real values come from `secrets/NETWORK.md`. Run commands that
change nftables or restart ocserv inside the CT through `systemd-run` and read
`journalctl`: a session dropped through the VPN would otherwise kill the
script.

```bash
ssh root@192.0.2.26 'mkdir -p /root/vpn-setup'
scp -r projects/home/proxmox/vpn root@192.0.2.26:/root/vpn-setup/
ssh root@192.0.2.26 '/root/vpn-setup/vpn/create-lxc.sh \
  --ip 192.0.2.29 --gateway 192.0.2.1 --dns 192.0.2.1 --ssh-pubkey /root/.ssh/authorized_keys'
ssh root@192.0.2.26 'pct push 102 /root/vpn-setup/vpn/install-ocserv.sh /root/install-ocserv.sh --perms 755'
ssh root@192.0.2.26 'pct exec 102 -- systemd-run --unit=ocserv-install /root/install-ocserv.sh \
  --lan-cidr 192.0.2.0/24 --dns 192.0.2.1 --server-ip 192.0.2.29 \
  --server-name vpn.example.com --ci-cidr 10.77.1.0/24 --ci-host 192.0.2.27 \
  --wg-cidr 10.77.2.0/24 --wg-port 51820'
```

`install-ocserv.sh` is idempotent: `ocpasswd`, `users.oath`, the certificate
and the CA are kept. `--client-ca` (with `--client-crl`) or an existing
`/etc/ocserv/ssl/client-ca.pem` enables certificate login. Changing auth
methods needs an ocserv restart; everything else is a reload that keeps
sessions.

## Let's Encrypt

A Cloudflare token with `Zone:DNS:Edit` on this zone only goes into the CT as
`/etc/letsencrypt/cloudflare.ini` (`600`, through a temp file and `pct push`;
delete the temp copies), never in argv.

```bash
pct exec 102 -- /root/setup-certbot.sh \
  --domain vpn.example.com --credentials /etc/letsencrypt/cloudflare.ini
```

The script is idempotent. It installs packages, moves an existing lineage to
`dns-cloudflare` or issues a new one, installs the deploy hook
`/etc/letsencrypt/renewal-hooks/deploy/ocserv-ssl.sh` (checks the pair, copies
it to `/etc/ocserv/ssl/server-{cert,key}.pem`, restarts ocserv only on a real
renewal), enables `certbot.timer` and runs `renew --dry-run`.

## Users (password + TOTP)

```bash
python3 projects/home/proxmox/vpn/vpnusers.py <user> \
  --pve 192.0.2.26 --ssh-key ~/.ssh/home-lab/proxmox_admin \
  --known-hosts ~/.ssh/home-lab/known_hosts_pve
```

Updates `/etc/ocserv/ocpasswd` and `users.oath` in the CT and puts the private
copy and QR into `secrets/home/vpn/` (`700`/`600`) without printing values.
Groups `lan,full`; rotate with `--force`. The client asks for the password
first, then the code. ocserv rejects a reused code, and repeated failures ban
the IP for a while.

## Client certificates

CA: RSA 4096, 10 years. The CA directory is stored in OpenBao as an archive
(`infra/vpn/client-ca`); `secrets/home/vpn/client-ca/` is its working copy.
`issue` and `revoke` change the directory, so write it back to OpenBao
afterwards. The CT has only `client-ca.pem` and `client-ca.crl`. Client certificate: RSA 2048, 2 years, clientAuth,
CN = user, OU = groups. In ocserv 1.3 a certificate works only as the primary
method (`auth = "certificate"`); password + TOTP is `enable-auth` for clients
without one.

```bash
python3 projects/home/proxmox/vpn/vpncerts.py init-ca --pve 192.0.2.26 --ssh-key … --known-hosts …
python3 projects/home/proxmox/vpn/vpncerts.py issue <user> --device phone [--groups lan]
python3 projects/home/proxmox/vpn/vpncerts.py revoke <serial|file.p12> --pve 192.0.2.26 --ssh-key … --known-hosts …
python3 projects/home/proxmox/vpn/vpncerts.py list
```

`issue` writes `secrets/home/vpn/clients/<user>-<device>.p12`, `.legacy.p12`
(for clients that reject AES-256/SHA-256) and `.password`. `revoke` updates
the CRL on the CT, runs `ocserv --test-config` and reloads. Repeat it with `--pve`
if the push failed or `--pve` was missing: an already revoked certificate is
pushed again. Rotation: `issue --force` keeps the old certificate valid and
prints its serial; install the new `.p12` on the device, then `revoke` that
serial with `--pve`. CI certificates:
`issue ci --device pulsar --groups ci` and `issue ci --device android --groups
ci` (also in OpenBao `secret/infra/vpn/clients/*`, see `docs/SECRETS.md`).

Cisco Secure Client: Diagnostics, Certificate Management, Import `.p12`; set
the group (`lan`/`full`) in the profile once.

## WireGuard

Nobody edits peers by hand; the scheduler (`vpn_peers`) is the source of
truth. The app sends its public key to `POST /v1/vpn/profile` and the scheduler
assigns an address. Every 30 s `wg-peer-sync` reads `GET /v1/vpn/peers` with a
separate read-only bearer and applies `wg syncconf` without dropping sessions; it
does so on every run, so a failed apply is repeated.
An invalid response (bad key, not `/32`, duplicates, HTTP error) is discarded
and the last valid `/etc/wireguard/peers.json` stays, so a scheduler outage
does not disconnect phones. Revoke with `POST /v1/vpn/profile/remove`; the
peer is gone within 30 s. In an emergency, stop `wg-quick@wg0`.

The `wireguard` module must be loaded on PVE
(`/etc/modules-load.d/wireguard.conf`): an unprivileged CT cannot load it, and
`install-wireguard.sh` checks with a probe interface. The router must forward
`51820/udp` to the CT.

Secrets: `secret/infra/vpn/wireguard#private_key` and
`secret/k8s/home-assistant/scheduler-auth#vpn_sync_token`, only as `600` temp
files deleted after install:

```bash
pct push 102 /root/vpn-setup/vpn/wg-peer-sync.sh /root/wg-peer-sync.sh --perms 755
pct push 102 /root/vpn-setup/vpn/install-wireguard.sh /root/install-wireguard.sh --perms 755
pct push 102 <tmp>/wg.key /root/wg.key --perms 600
pct push 102 <tmp>/sync.token /root/sync.token --perms 600
pct exec 102 -- systemd-run --wait --unit=wg-install /root/install-wireguard.sh --address 10.77.2.1/24 \
  --sync-url https://alarms.home.example.com/v1/vpn/peers \
  --private-key-file /root/wg.key --sync-token-file /root/sync.token
pct exec 102 -- rm -f /root/wg.key /root/sync.token
```

`--wait` matters: the installer reads the key files only after `apt-get`, and the
last command deletes them. A rerun without the key files keeps the installed key and token. To test
without a phone, run a `wgt0` client in a separate network namespace on PVE
with `10.77.2.250/32` and a default route through the tunnel.

## Checks

```bash
pct exec 102 -- systemctl is-active ocserv
pct exec 102 -- nft list chain inet vpn forward
pct exec 102 -- certbot renew --dry-run --no-random-sleep-on-renew
pct exec 102 -- wg show wg0
pct exec 102 -- journalctl -u wg-peer-sync -n 20
openconnect --authenticate --user=<user> --authgroup=lan \
  --resolve vpn.example.com:192.0.2.29 https://vpn.example.com/
python3 -m unittest discover -s projects/home/proxmox/vpn -p 'test_*.py'
```

`--authenticate` prints the session cookie; do not publish the output. For a
certificate add `--certificate <file>.p12 --passwd-on-stdin < <file>.password`;
a VPN password prompt means the certificate was not accepted. With the
emergency self-signed certificate the client checks the public key
`pin-sha256`.

## Rollback

`pct stop 102 && pct destroy 102`. Users, the certificate and the WireGuard key
live inside the CT; outside the host only `secrets/home/vpn/` and OpenBao
remain. Re-add users after a rebuild; WireGuard peers come back from the
scheduler.
