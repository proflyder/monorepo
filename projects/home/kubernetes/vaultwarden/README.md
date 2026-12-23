# Vaultwarden

A Bitwarden-compatible server (official apps, browser extensions, `bw` CLI) on
K3s at `https://passwords.<home-domain>/`, LAN/VPN only through Traefik and
`home-allowlist`.

It gives a person easy access to passwords and keeps a copy of OpenBao secrets
on every device. Bitwarden clients keep an encrypted offline cache, so if the
home server dies the data is still on the phone and the Mac (without sync).
OpenBao (`secret/{k8s,ci,infra}/*`) stays the source of truth for machine
secrets.

## Layout

Flux Kustomization `vaultwarden` (`kustomization.yaml` to `manifests/`):
namespace, ExternalSecret, NetworkPolicies (ingress 8080 only from the node and
LAN, egress only DNS), PVC `vaultwarden-data` (`local-retain` 2Gi, `keep` +
`prune: disabled`), Deployment (`Recreate`, one SQLite writer), Service,
IngressRoute.

- Image `docker.io/vaultwarden/server` by digest (`versions.sh`), non-root
  (65534), read-only rootfs, port 8080, WebSocket notifications on the same
  port.
- Signups are closed (`SIGNUPS_ALLOWED=false`); accounts come by invitation
  from `/admin`. There is no SMTP: the invited address registers itself on the
  login page.
- No outbound traffic: site icons are not fetched and the push relay is not
  configured (mobile clients sync on open and by pull).
- `/admin` settings are not persisted (`CONFIG_FILE` in `/tmp`); configuration
  is only the env in the manifest.
- Data (`db.sqlite3`, `attachments/`, `sends/`, `rsa_key*`) lives in PVC
  `vaultwarden-data`. The daily offsite backup (`projects/home/backup/offsite`)
  takes an online SQLite copy and a tar of the rest.

## Secrets

| OpenBao | Contents |
|---|---|
| `secret/k8s/vaultwarden/vaultwarden-admin#ADMIN_TOKEN` | Argon2id PHC hash of the `/admin` password (ESO to env) |
| `secret/infra/vaultwarden/admin#admin_password` | the `/admin` password itself, for a human login |

Changing the `/admin` password: new random password, Argon2id
(`m=65540,t=3,p=4`, same as `vaultwarden hash`), both fields into OpenBao,
then
`kubectl -n vaultwarden annotate externalsecret vaultwarden-admin force-sync="$(date +%s)" --overwrite`
and `kubectl -n vaultwarden rollout restart deployment/vaultwarden`.

## Deploy

Flux reconciles everything (`vaultwarden` Kustomization, dependsOn
`platform`). `HOME_DOMAIN`, `NODE_LAN_IP` and `LAN_CIDR` come from
`secret/k8s/flux-system/settings`. After a merge to `develop`:

```bash
mise run kubectl -- -n flux-system annotate kustomization/vaultwarden \
  reconcile.fluxcd.io/requestedAt="$(date +%s)" --overwrite
mise run kubectl -- -n vaultwarden get pod,pvc,externalsecret
```

To upgrade, put the new digest in `versions.sh` **and**
`manifests/vaultwarden.yaml` (a test compares them), then merge.

The DNS record `passwords.<home-domain>` is manual (`cloudflare_dns.py`,
`../README.md`).

## First login

1. `https://passwords.<home-domain>/admin` with the password from
   `secret/infra/vaultwarden/admin`, Users, Invite (owner's email).
2. `https://passwords.<home-domain>/`, Create account with that email. The
   master password lives only in your head or on paper; it cannot be
   recovered.
3. Bitwarden apps: choose Self-hosted at login, Server URL
   `https://passwords.<home-domain>`. Away from home, use the VPN.

## Copy of OpenBao secrets

`sync_openbao.py` copies every `secret/{ci,k8s,infra}/*` path into the
`OpenBao` folder: a Secure Note `openbao:<path>` (short values as hidden
fields, long ones as attachments), separate SSH key items `ssh:infra/ssh/...`
for the Bitwarden SSH agent, and `openbao:bootstrap` (operator token; recovery
keys and the seal key are updated only if they are on disk; a value whose file is
missing keeps its last copy). It is idempotent: field `_digest` is written after
the attachments, so an interrupted item is repeated on the next run; paths deleted in OpenBao
are only marked. Edit in OpenBao, then rerun:

```bash
bw config server https://passwords.<home-domain> && bw login
export BW_SESSION=$(bw unlock --raw)
mise run vault:sync -- --dry-run
mise run vault:sync
bw lock
```

`bw config` and `bw login` are needed once.

## Restore

From offsite (`restic restore`): `sqlite/vaultwarden.sqlite3` becomes
`db.sqlite3` and `vaultwarden/files.tar` is unpacked next to it, in the root
of PVC `vaultwarden-data`, with the Deployment stopped
(`kubectl scale --replicas=0`); then `--replicas=1`.
