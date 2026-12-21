# External Secrets Operator

ESO in namespace `external-secrets` reads KV v2 `secret/` in OpenBao through
Kubernetes auth and creates Kubernetes Secrets in application namespaces.
OpenBao is the source of truth; path map and write procedure:
`docs/SECRETS.md`. Chart and image versions (by digest): `EXTERNAL_SECRETS_*`
in `projects/home/kubernetes/versions.sh`.

| File | Contents |
|---|---|
| `kustomization.yaml` | Flux entry point (`platform-external-secrets`): namespace, HelmRelease, store, values |
| `manifests/helmrelease.yaml` | ESO release (live name and namespace) |
| `manifests/clustersecretstore.yaml` | `ClusterSecretStore/openbao` to `http://openbao.openbao.svc:8200`, `path: secret`, `version: v2`, role `external-secrets` |
| `deploy.sh` | emergency manual apply of application ExternalSecrets (`mise run admin:external-secrets`; `--skip-secrets` only checks the operator and store) |
| `test_external_secrets.py` | path and ownership contracts |

ExternalSecret manifests sit next to their projects and are applied by those
projects' Flux Kustomizations. On a clean cluster a human installs ESO first
(otherwise nothing can create `flux-settings`): `../flux/README.md`.

OpenBao permissions (`openbao/configure.py`): policy `k8s-read` reads only
`secret/data/k8s/*` and metadata; role `external-secrets` for SA
`external-secrets/external-secrets`, TTL 20 min, max 1 h, default audience.

## Adding a secret

1. Write the value to `secret/k8s/<ns>/<name>` (`docs/SECRETS.md`: GET, merge,
   POST with `options.cas`, never print values) and add the path to
   `platform/workstation/catalog.json` and `docs/SECRETS.md`.
2. Add an ExternalSecret next to the project, following the existing ones:
   `secretStoreRef: {name: openbao, kind: ClusterSecretStore}`,
   `key: k8s/<ns>/<name>`, `creationPolicy: Owner`, `deletionPolicy: Retain`,
   `refreshInterval: 1h`, listed in the component's `kustomization.yaml`. For
   an application secret, also add the manifest to the list in `deploy.sh`.
3. Merge to `develop`; check that `get externalsecret <name>` shows
   `SecretSynced`.

Taking over an existing Secret is safe: with `creationPolicy: Owner` ESO
updates the same object (UID stays, pods do not restart).

## Rotation and failure

```bash
mise run kubectl -- -n <ns> annotate externalsecret <name> force-sync="$(date +%s)" --overwrite
```

Consumers that read the secret only at start (Grafana, agent-host, scheduler,
HA executors) pick up the value after a controlled rollout. If ESO is down,
existing Secrets stay; `deploy.sh` fails closed and never recreates values from
local files.
