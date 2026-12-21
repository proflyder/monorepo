---
name: cloudflare
description: Explains how the Cloudflare side is organised (DNS records, the outbound tunnel, DNS-01 certificates, the heartbeat Worker), what is code and what is manual, and how to add a hostname or tunnel route. Use when adding or changing a home hostname, a public tunnel route, a Cloudflare token or the Worker. Not for storing the tokens themselves (use secrets).
---

# Cloudflare

Facts: [docs/NETWORK.md](../../../docs/NETWORK.md#https-names-lanvpn) (HTTPS names, tunnel routes),
[docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md), ingress runbook
[projects/home/kubernetes/ingress/README.md](../../../projects/home/kubernetes/ingress/README.md).
Tokens: `infra/cloudflare/*`, `k8s/cert-manager/cloudflare-api-token`, the tunnel token under
`k8s/` (paths in `docs/SECRETS.md`).

## What is where

| Piece | Managed by |
|---|---|
| Home A records (DNS only, private address, LAN/VPN only) | `projects/home/kubernetes/cloudflare_dns.py`, run by hand; not Flux |
| Wildcard certificate | cert-manager DNS-01, Flux |
| Tunnel (`cloudflared` in K3s, outbound only) | remotely managed in the Cloudflare dashboard; routes listed in NETWORK.md |
| Heartbeat Worker | `solutions/heartbeat`, deploy per `docs/OPERATIONS.md` |

## Add a home hostname

1. Add the Traefik route under `projects/home/kubernetes/ingress/routes/` (PR, Flux applies it).
2. Add the name to `cloudflare_dns.py`; the owner or an `admin:*` task runs it.
3. Update the name list in NETWORK.md; run the ingress `verify.sh` checks.

## Public exposure

Public HTTP goes only through the tunnel, path-restricted, everything else 404. A new public
route is a security decision: write it up in `docs/DECISIONS.md` and get the owner's approval;
the route itself is added in the dashboard by the owner. Never open router ports for HTTP.
