# OpenBao (secret server, UI, CI and pods, External Secrets)

One OpenBao server (chart `openbao/openbao`; versions and digests are
`OPENBAO_*` in `projects/home/kubernetes/versions.sh`) in namespace `openbao`
on the K3s node. UI and API at `https://vault.<home-domain>/` through Traefik
with the shared allow-list. It is deployed by hand, not by Flux: OpenBao is the
source of every Secret and must be recoverable without GitOps. KV path map and
write procedure: `docs/SECRETS.md`. ESO delivers application secrets
(`projects/home/kubernetes/external-secrets/README.md`).

Public examples use `home.example.com` and `192.0.2.0/24`; real names are in
`secrets/home/ingress.env`.

## Decisions

| What | Choice | Why |
|---|---|---|
| Storage | `raft` on a 10 GiB local PV | snapshot/restore without an external DB; one node, no HA claimed |
| Seal | `static` auto-unseal, 32-byte key in Secret `openbao-seal` | the server unseals itself after a reboot, without a human or KMS |
| TLS | terminated in Traefik, listener `8200` without TLS | shared wildcard certificate and allow-list |
| Audit | declarative `audit "file" "stdout"` to Alloy to Loki | 2.7 forbids enabling audit through the API; a full disk does not block requests |
| Human | `userpass` + policy `admin` + TOTP | UI login with username and password |
| CI | `jwt` mount `github` (GitHub OIDC), no static tokens | roles bound to repository/environment/ref, TTL 10 min |
| Pods | `kubernetes` auth via TokenReview | SA identity, used by ESO |

The cost of the static seal: the key sits on the same node as the raft data,
so compromising the node gives both. Move to `awskms`/`pkcs11`/transit once a
KMS or HSM exists. The key is not in the snapshot, so a PV copy without the
Secret is useless. The only copy of the key and recovery keys outside the
cluster is in the owner's Bitwarden (`Home recovery`).

## Install and upgrade

```bash
export OPENBAO_NODE_SSH='ssh -i … -o UserKnownHostsFile=… labuser@192.0.2.27'
mise run admin:openbao
mise run admin:openbao-bootstrap
mise run admin:openbao-verify -- --kubernetes
```

`deploy.sh` is idempotent: namespace, Secret `openbao-seal`, PV/PVC,
`helm upgrade --install`, the Cloudflare A record (`--skip-dns` leaves DNS
alone), IngressRoute. Without a local `seal.key` it keeps the live
`openbao-seal` and never generates a key over it.

Upgrade: take a snapshot, edit `versions.sh`, `mise run admin:openbao`, then
`mise run kubectl -- -n openbao delete pod openbao-0`. The StatefulSet is
`OnDelete`; auto-unseal does the rest.

`bootstrap.sh` (once): `bao operator init -recovery-shares=5
-recovery-threshold=3`, `configure.py`, revoke the initial root token (if
OpenBao does not confirm it, the token stays in `init.json` and the script fails).
`configure.py` can be rerun with any admin token
(`BAO_TOKEN=… ./configure.py --addr https://vault.<domain> --resolve-ip <node>`);
it does not change existing passwords or entries. Role `deploy-station` and
policy `ci-station` are created only with
`--station-repository <owner>/<repo>` (or `OPENBAO_STATION_REPOSITORY`).

## Temporary root token (2.6+)

On 2.6+ `bao operator generate-root` goes to the authenticated
`/sys/generate-root-token` and returns `403` without an admin token; the legacy
`/sys/generate-root/*` endpoints are off
(`disable_unauthed_generate_root_endpoints = true`). Generating root from
recovery keys:

1. `mise run helm -- get values openbao -n openbao -o yaml`, keep the original,
   add `disable_unauthed_generate_root_endpoints = false` to the listener in a
   copy, `helm upgrade` with the same chart version, delete pod `openbao-0`,
   wait for Ready.
2. Inside the pod run `bao operator generate-root -init -format=json` (keep
   nonce and otp) and enter 3 recovery keys (`-nonce=<nonce> -`, key on stdin).
3. Decode `encoded_token` with the otp, do the work, revoke the token
   (`auth/token/revoke-self`).
4. Restore the original values and delete the pod.

Keep the window with the legacy endpoints open as short as possible. Never
print the token or keys; temp files are `600` and get deleted.

## Human login and TOTP

- `https://vault.<home-domain>/ui/`, method **Username**; the name is in
  `secrets/openbao/username`, policy `admin`, TTL 8 h (max 24 h). Only the
  human knows the password (there is no file; `verify.sh` then skips the live
  login).
- `admin`: `*` with `sudo`, except `sys/seal`, `sys/step-down`, `sys/raw/*`,
  `sys/replication/*`, `sys/rotate`, `sys/rekey/*`,
  `sys/rekey-recovery-key/*`.
- TOTP: method `human-totp` (SHA1/6/30 s, issuer `OpenBao home`), enforced on
  `auth/userpass`. Without `--enforce-totp`, `configure.py` leaves enforcement
  alone and only reports it.

Re-issuing the device: admin token, `entity_id` from `auth/token/lookup-self`,
`identity/mfa/method/totp/admin-destroy`, then `admin-generate` with
`method_id` (`secrets/openbao/totp-method-id`), show the QR from
`data.barcode` locally only, `configure.py --enforce-totp`, test a login with a
code. Keep the admin token until the login works (it can remove enforcement:
`DELETE identity/mfa/login-enforcement/userpass-totp`). Lost phone: recovery
keys, root, then the same re-issue.

## Auth methods and policies

| Mount | Role | Policy | Access |
|---|---|---|---|
| `userpass` | human | `admin` | see above |
| `github` | `android-distribute` | `ci-android` | PR CI: `environment=Android`, `ref=refs/pull/*/merge`, `event_name=pull_request`, `job_workflow_ref=…/_android-release.yml@refs/pull/*/merge` |
| `github` | `android-release` | `ci-android` | manual release: `ref=refs/heads/develop`, `event_name=workflow_dispatch`, `_android-release.yml@refs/heads/develop` |
| `github` | `android-cleanup` | `ci-android` | App Distribution cleanup: `ref=refs/heads/develop`, `event_name` in {`schedule`, `workflow_dispatch`}, `_cleanup.yml@refs/heads/develop` |
| `github` | `deploy-station` | `ci-station` | `repository`, `environment=Station`, no `ref` claim |
| `kubernetes` | `external-secrets` | `k8s-read` | SA `external-secrets/external-secrets` |
| `kubernetes` | `k8s-smoke` | `k8s-read` | smoke Job |
| `kubernetes` | `backup` | `backup` | snapshot CronJob |
| `kubernetes` | `agent-host-<i>-eso` (`work`, `personal`) | `agent-host-<i>-eso` | SA `agent-host-<i>/agent-host-secrets` (namespaced `SecretStore`), reads only `secret/k8s/agent-host-<i>/*` |

- GitHub roles: `user_claim=job_workflow_ref`, TTL 10 min, max 15 min,
  `clock_skew=60`, audience is the public OpenBao URL. The OIDC claim names the
  called reusable file, so renaming `_android-release.yml` or `_cleanup.yml`
  requires rerunning `configure.py`.
- `deploy-station` has no `ref`: the GitHub Environment `Station` limits refs,
  not the role.
- `ci-android` reads exactly `secret/ci/android-distribute`; `ci-station`
  reads exactly `secret/ci/deploy-station`; `k8s-read` reads `secret/k8s/*`;
  `k8s-read` and `secrets-gateway` have `deny` on `secret/k8s/agent-host-<i>/*`;
  `agent-host-<i>-eso` reads `secret/k8s/agent-host-<i>/*` without `list`;
  `backup` has only `sys/storage/raft/snapshot`; `operator-kv` (the owner's
  token) has create/read/update on `secret/{ci,k8s,infra}/*`, no delete, no
  `sys/*` or `auth/*`.
- Trust model: PRs from forks get neither Environment secrets nor OIDC. Anyone
  who can push a branch to the repository can get the Android secrets; that is
  accepted for a single-owner repository.
- The deployment branch policy of Environment `Android` must allow PR head
  branches and `develop` (`*`, `*/*`), otherwise the job fails before getting
  an OIDC token; the role restricts the ref.
- `secret/ci/test` and `secret/k8s/test` are non-secret smoke probes (a
  workload policy must not read `secret/ci/*`).

The station firmware is installed by `station-updater` in K3s
(`projects/home/kubernetes/station-updater`, decision 77), not by CI. Its HA
token is `secret/k8s/home-assistant/station-updater` via ESO. Role
`deploy-station`, policy `ci-station` and `secret/ci/deploy-station` are unused
but still created by `configure.py`; removing them is a separate owner task
(OpenBao admin).

## Kubernetes auth

The chart enables `authDelegator` (`system:auth-delegator` for SA `openbao`).
`mise run admin:openbao-verify -- --kubernetes` creates namespace
`openbao-smoke` and a Job: login, read `secret/k8s/test`, denied on
`secret/ci/test`, `secret/infra/test` and on writes.

## Backup and restore

CronJob `openbao-raft-snapshot` (03:17 UTC, role `backup`) writes a snapshot to
PVC `openbao-backups` (`/srv/k3s/volumes/openbao-backups`) and keeps 7 files.
Manual: `mise run kubectl -- -n openbao create job
--from=cronjob/openbao-raft-snapshot snapshot-manual`.

Restore: the PVC is mounted only by the CronJob, so read the file with a
temporary pod mounting it, copy it into `openbao-0` and run
`bao operator raft snapshot restore -force` (it overwrites all of raft; stop
consumers first). Local drill: `restore_drill.py`; order: `docs/REBUILD.md`
(section 6).

## Rotation

- **Seal key**: a new key with a new `current_key_id` (e.g. `static-2`), the
  old one as `previous_key`; apply, wait for unseal, remove `previous_key`,
  restart.
- **Root**: only via recovery keys; revoke after use.
- **CI roles**: edit `configure.py` and rerun.
- **Application secrets**: value into OpenBao, then
  `mise run kubectl -- -n <ns> annotate externalsecret <name> force-sync="$(date +%s)" --overwrite`.

## Checks

```bash
mise run admin:openbao-verify -- --kubernetes
python3 -m unittest discover -s projects/home/kubernetes/openbao -p 'test_*.py'
```

`verify.sh` compares every live policy with `configure.py` when `BAO_TOKEN` holds
an admin token (or the live human login worked) and fails on a difference or an
unreadable policy; without a token it prints `SKIP`. The comparison alone:
`BAO_TOKEN=… ./configure.py --addr https://vault.<domain> --resolve-ip <node>
--check-policies`. After an edit of a policy, rerun `configure.py`.

Expect `initialized=true`, `sealed=false`, `recovery_seal=true`,
`storage_type=raft`; after deleting the pod it becomes Ready again without a
human.

## Troubleshooting

- `503` from Traefik: the pod is not Ready (sealed or not initialised) or the
  allow-list blocks you.
- `error parsing 'audit'`: `audit` has two labels, type and path.
- `invalid audience (aud) claim`: the k8s role has an `audience`; it must be
  empty (the pod token is projected with the API server audience).
- Loop of `failed to setup audit table` / `unable to open … for writing`: raft
  still has an audit device whose path is not mounted. Temporarily mount an
  `emptyDir` at the old path, restart the pod (the declarative config disables
  the device), remove the `emptyDir`, restart again.
- `cannot enable audit device via API`: use only the declarative `audit`.
