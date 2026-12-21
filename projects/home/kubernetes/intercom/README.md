# intercom on K3s

Call signalling between the phone and the speaker; code and contract:
[`solutions/intercom`](../../../../solutions/intercom/README.md).

- `manifests/intercom.yaml`: Deployment (1 replica, `Recreate` because call
  state is in memory), NodePort `${INTERCOM_NODE_PORT}`, probes run
  `intercom -healthcheck`.
- `manifests/external-secrets.yaml`: `ExternalSecret/intercom`.
- The HTTPS route `intercom.<HOME_DOMAIN>` and NetworkPolicy
  `intercom-ingress` belong to the ingress unit (`../ingress/routes/`): LAN/VPN,
  pod CIDR, kubelet probes.

## Deploy

Flux (`Kustomization/app-intercom`) applies `manifests/` from `develop`; the
`INTERCOM_IMAGE` comes from `deploy/home-apps`. Secrets (`docs/SECRETS.md`):

- the service token for the app token snapshot,
  `scheduler-auth#service_token`; intercom needs neither the legacy `token`
  nor `app_tokens`;
- `secret/k8s/home-assistant/intercom#station_token` (at least 32 random
  bytes, different from the app token);
- `secret/k8s/flux-system/app-settings#INTERCOM_NODE_PORT`.

The node filter `../scheduler/nft` restricts the NodePort (LAN/VPN and pod
CIDR); reinstall it after a port or network change. The NodePort is the
fallback when DNS or Traefik breaks.

Rollback: revert the pins commit (if needed, first
`flux suspend kustomization/app-intercom`). There is no manual deploy script.

## Clients

Firebase Remote Config, JSON parameter `home_connection`:

```json
{"intercomBaseUrl": "https://intercom.home.<home-suffix>"}
```

No `/v1`, no port, no trailing `/`. Through Traefik `https` is required; the
fallback NodePort allows `http`.

`Watch` is a long server-streaming Connect call over HTTP/1.1: the route sets
`flushInterval: 100ms`, Traefik sets `writeTimeout: 0s` and
`idleTimeout: 1800s`.

## Checks

```bash
TOKEN=$(tr -d '\r\n' < secrets/home/intercom.token)
curl -fsS -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -d '{}' \
  "https://intercom.home.<home-suffix>/home.v1.IntercomService/ListEndpoints"
curl -sS -N --http1.1 --max-time 120 -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -d '{}' \
  "https://intercom.home.<home-suffix>/home.v1.IntercomService/Watch"
```

`ListEndpoints` returns `{}` or `{"endpoints":[...]}`; `Watch` stays open
until `--max-time` with no `504` and no drop at 60 s.
