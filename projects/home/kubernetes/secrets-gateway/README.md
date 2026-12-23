# secrets-gateway (home deployment)

Owner-only secrets API for the app. Flux (`Kustomization/app-secrets-gateway`,
image `SECRETS_GATEWAY_IMAGE` from pins). One Deployment in `home-assistant`,
ClusterIP `:8096`; PVC `secrets-gateway-state` keeps used step-up nonces (for
at most 60 seconds). The owner reaches it through Traefik at
`secrets.<HOME_DOMAIN>` (IngressRoute `secrets-gateway` in
`../ingress/routes/routes.yaml`, middleware `home-allowlist`); it is closed
outside LAN/VPN. In-cluster callers: Traefik, mcp-gateway (health check).
Service contract: `solutions/secrets-gateway/README.md`.

## Owner setup (once)

Prerequisites: `mise run secrets:login` (operator token on the workstation) and
`mise run kubectl -- ...` access.

1. **DNS record.** One A record `secrets.<HOME_DOMAIN>` to the node LAN
   address, Cloudflare DNS only (not proxied). The wildcard certificate covers
   it; Flux does not create it.

   ```bash
   mise run secrets:file home/vpn/cloudflare.env
   python3 projects/home/kubernetes/cloudflare_dns.py \
     secrets/home/vpn/cloudflare.env secrets.<home-domain> <node-lan-ip>
   mise run secrets:clean
   ```

2. **Policy and Kubernetes auth role.** Applied by the same bootstrap as the
   other OpenBao policies (policy file `policy.hcl` here):
   `mise run admin:openbao-bootstrap`. It creates policy `secrets-gateway` and
   `auth/kubernetes/role/secrets-gateway` (SA `secrets-gateway` in
   `home-assistant`, TTL 20m/1h, audience `secrets-gateway`). No root or
   operator token reaches the pod.

3. **Merge.** `deploy-home` publishes the digest and Flux applies
   `app-secrets-gateway`. If the merge lands before step 2, the pod stays
   `Pending` (no Secret volume) and the Kustomization retries every minute;
   other apps do not depend on it.

4. **Sync ESO and wait for the pod.** ESO refreshes hourly; force it:

   ```bash
   mise run kubectl -- -n home-assistant annotate externalsecret secrets-gateway \
     force-sync="$(date +%s)" --overwrite
   mise run kubectl -- -n home-assistant wait --for=condition=Ready \
     externalsecret/secrets-gateway --timeout=120s
   mise run kubectl -- -n home-assistant get secret secrets-gateway \
     -o go-template='{{range $k, $v := .data}}{{$k}}{{"\n"}}{{end}}'
   ```

   The Secret must hold only `service_token`. `readyz` needs a fresh access
   snapshot and a reachable OpenBao.

5. **Enroll the phone.** A one-time code is created in OpenBao and only the
   code is written to a 0600 file; stdout prints the path, not the code:

   ```bash
   mise run admin:secrets-device-enroll
   ```

   Default file `secrets/local/secrets-gateway/device-enroll.txt`, valid
   15 minutes. On the phone open System, Secrets, enroll phone, and enter the
   code. The app creates an EC P-256 key in Android Keystore (StrongBox when
   present) and sends the public key, the key attestation chain and the code.
   The server checks the code hash (constant time, single use, with backoff),
   stores the public key and device id, and sends a push. Delete the file
   afterwards.

   Creating a new code already removes the old device: until the new enrolment
   succeeds no phone can confirm a step-up. Revoke without the phone:

   ```bash
   mise run admin:secrets-device-enroll -- --revoke
   ```

   Revocation deletes the key from OpenBao. The service reads it on every
   request, so new step-ups and reveals stop without a pod restart (open
   5-minute sessions stop too). It leaves a marker in OpenBao that the service
   polls at most every 30 seconds and then sends one "phone revoked" push.

## Checks

```bash
mise run kubectl -- -n home-assistant get deploy secrets-gateway
mise run kubectl -- -n home-assistant logs deploy/secrets-gateway --tail=50
mise run kubectl -- -n home-assistant port-forward svc/secrets-gateway 8096:8096
TOKEN="$(cat secrets/local/app-tokens/owner.token)"
curl -fsS http://127.0.0.1:8096/v1/secrets -H "Authorization: Bearer $TOKEN"
curl -fsS http://127.0.0.1:8096/v1/device -H "Authorization: Bearer $TOKEN"
```

`403 module_forbidden`: the token is not the owner's. `502 openbao_forbidden`:
role or policy missing, or the pod has no SA token. `GET /v1/device` shows
whether a phone is enrolled.

## Secrets and network

- `secret/k8s/home-assistant/scheduler-auth#service_token` to `service_token`
  (access snapshot and bearer for phone-push).
- `secret/k8s/home-assistant/secrets-gateway-device`: public key, device id,
  enrollment time, attestation hash and one-time code hash. Only a code check
  hides it from the HTTP API: `deny.json` cannot list it, because `policy.hcl`
  is generated from that file and the pod needs access. The pod reads it via
  role `secrets-gateway`; ESO does not sync it.
- `secret/k8s/home-assistant/secrets-gateway` is the old TOTP secret, unused
  by the code. It stays in `deny.json` until the path is deleted from OpenBao.
- ConfigMap `secrets-gateway-config` is built by kustomize from
  `manifests/catalog.json` and `manifests/deny.json`. A test compares the
  catalog with `platform/workstation/catalog.json`; `policy.hcl` is generated
  from the same `deny.json`.
- The SA token is projected with audience `secrets-gateway`;
  `automountServiceAccountToken: false`.
- NetworkPolicy: ingress from Traefik, mcp-gateway and the node
  (port-forward); egress to OpenBao `:8200`, scheduler `:8098`, phone-push
  `:8095`, DNS `:53`. No internet.
- Rollback: a revert commit in `develop`; emergency path with a pin
  (`SECRETS_GATEWAY_IMAGE`): [`../flux/README.md`](../flux/README.md#rollback). The device key stays in OpenBao; PVC
  `secrets-gateway-state` stays and Flux does not delete it.
