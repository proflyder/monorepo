# HTTPS ingress (`*.home.example.com`)

Traefik and cert-manager give LAN/VPN access to home services by name under a
private suffix (example `home.example.com`) with a Let's Encrypt wildcard
certificate. Direct LAN addresses and NodePorts remain the fallback.

| Path | Flux Kustomization | Contents |
|---|---|---|
| `cert-manager/` | `platform-cert-manager` | cert-manager HelmRelease (CRDs `CreateReplace`) |
| `traefik/` | `platform-traefik` | Traefik HelmRelease (`hostNetwork`, 80/443, redirect 80 to 443) |
| `routes/` | `platform-routes` | ClusterIssuers `letsencrypt-staging`/`-prod`, Certificate `home-wildcard`, Middleware `home-allowlist`, IngressRoutes, HAOS EndpointSlice, NetworkPolicy `intercom-ingress`, ExternalSecret `cloudflare-api-token` |

Routes (`routes/routes.yaml`): `ha` to HAOS, `grafana`, `alarms` to the
scheduler, `currency` to currency-bot, `control` to ha-control (`/v1/system/`,
`/v1/chat/` and `/v1/assistant/` go to mcp-gateway), `secrets` to
secrets-gateway (owner-only secrets API), `intercom`. `vault` is served by
`openbao/deploy.sh`, `passwords` by `vaultwarden/`, `nexus` by `nexus/`.

Apply order: `../flux/README.md`. Chart versions: `../versions.sh` (repeated in
the HelmReleases; a test checks they match). Private `HOME_DOMAIN`,
`LAN_CIDR`, `HAOS_ADDRESS` come from `flux-settings`. DNS A records (DNS only,
not proxied; the wildcard does not cover the apex) are manual, see
`../README.md`.

## Traps

- Traefik runs in `hostNetwork`, so HA sees the node address as the source and
  trusts `http.trusted_proxies: <node>/32`; no need to widen it to the pod
  CIDR. Dashboard and API are not published; Traefik Prometheus metrics are off
  (9100 belongs to node-exporter).
- Ports 80/443 need `NET_BIND_SERVICE`. As UID 65532 the capability never
  reaches the effective set (containerd gives no ambient capabilities and the
  binary has no file capabilities). So it runs as root with `drop: [ALL]` +
  `add: [NET_BIND_SERVICE]`, read-only root, no privilege escalation.
- All routes and the certificate live in namespace `traefik` (one Certificate
  instead of copies of the TLS Secret; needs `allowCrossNamespace=true`).
- The solver secret `cloudflare-api-token` lives in `cert-manager`: a
  ClusterIssuer resolves secrets in the cluster resource namespace. Value:
  `secret/k8s/cert-manager/cloudflare-api-token` (Zone DNS Edit on one zone,
  see `docs/SECRETS.md`).
- `home-allowlist`: LAN CIDR (VPN clients are NATed to a LAN address), pod
  CIDR, loopback.
- intercom `Watch` is long server streaming: the route has
  `flushInterval: 100ms`; `websecure` has `readTimeout: 60s`,
  `writeTimeout: 0s`, `idleTimeout: 1800s`.
- Flux has no staging certificate. To test DNS-01, apply a separate
  `Certificate` with `letsencrypt-staging` temporarily and delete it.

## Checks

```bash
HOME_DOMAIN=home.example.com NODE_IP=192.0.2.27 ./projects/home/kubernetes/ingress/verify.sh
python3 -m unittest projects/home/kubernetes/ingress/test_templates.py
mise run kubectl -- -n traefik get certificate,ingressroute,middleware
mise run kubectl -- -n cert-manager get challenge,order
```

`verify.sh` is read-only: DNS through the authoritative NS, HTTPS codes,
redirect, Grafana/control/scheduler health, issuer (not staging), HA
WebSocket returns 101. After the checks HA must have no `ip_ban` for the node
address.

## Rollback

Revert in `develop`; to stop Flux in an emergency, freeze the Kustomization
(`../flux/README.md`, Rollback).
Deleting `platform-routes` removes the routes and leaves the applications; the
direct LAN NodePorts (scheduler, control, Grafana) keep working. Delete DNS
records separately.
