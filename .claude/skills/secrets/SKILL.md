---
name: secrets
description: Explains where each kind of secret lives (OpenBao paths, catalogue files, how a pod or CI job receives it) and how to add or rotate one. Use when a task needs a credential, token, key or host access, or adds, moves or rotates a secret. Not for Cloudflare token specifics (use cloudflare).
---

# Secrets

Canonical map: [docs/SECRETS.md](../../../docs/SECRETS.md). Machine catalogue:
`platform/workstation/catalog.json`. Workstation: [docs/WORKSTATION.md](../../../docs/WORKSTATION.md).
Never print, log or copy a value; never put one in Git, a skill or chat.

## Where things live

- `secret/k8s/<ns>/<name>`: app secrets. A pod gets one through an `ExternalSecret` in its
  manifests (example: `projects/home/kubernetes/pve-exporter/manifests/external-secret.yaml`);
  ESO is set up in `projects/home/kubernetes/external-secrets/`.
- `secret/ci/<name>`: CI jobs read them through GitHub OIDC.
- `secret/infra/<group>/<name>`: owner and agent access (SSH keys, tokens, private docs).
- Host addresses and users: `secrets/NETWORK.md` (private, from `mise run secrets:pull`); keys in
  `~/.ssh/home-lab/`. Order of lookup: SECRETS.md "Host access", then those files, then OpenBao.

## Use one

- Scripts: `mise run admin:<task>` (fnox profile in `fnox.toml`). One-off:
  `mise run secrets:exec -- -P <profile> exec -- <cmd>`. `mise run doctor` shows what is missing.
- A value only the owner has: ask with the T3 tool `request_secret` (`delivery: file`), never in chat.

## Add or rotate

1. Write to OpenBao with the operator token: GET, merge, POST with `options.cas` (no PATCH).
2. New path: add it to `catalog.json` and a row in `docs/SECRETS.md`; a new consumer pod gets an
   `ExternalSecret`, a new script gets a `fnox.toml` profile and an `admin:*` task.
3. `mise run secrets:check` must be clean. Rotation: write the new value, restart or let ESO
   refresh the consumer, verify, then revoke the old one at its issuer.
4. Tell the owner to run `mise run vault:sync`. Policies and auth methods: only on their request.
