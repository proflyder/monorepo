# INF1. Kubernetes and home infrastructure

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Scope: `projects/home/**` except `projects/home/kubernetes/scheduler`, at `ec2d00fc`.

## INF1-08. Changes to assistant prompts do not reach the running assistant

- P2, bug, size M
- Where: `K/agent-host/personal/kustomization.yaml:13-26`, `K/agent-host/work/kustomization.yaml:12-19`, `K/agent-host/chart/templates/deployment.yaml:22-27`, `solutions/agent-host/crates/agent-host/src/reload.rs:161-170`, `solutions/agent-host/crates/agent-host/src/cli_stream/mod.rs:58`
- Problem: The persona, context and channel prompts are read once at start. `ConfigReload` compares only `agent.yaml`. The ConfigMap name has no hash and the pod template has no checksum, so a merge that changes only a prompt file is reported as deployed while the old text stays in use until an unrelated restart.
- Fix: include the prompt and skill files in the revision that `ConfigReload` compares and restart when idle. M

## INF1-10. Every merge to develop upgrades both agent-host releases and runs a model turn

- P2, design, size M
- Where: `K/agent-host/flux/base/helmrelease.yaml:15`, `:27-35`, `K/agent-host/chart/templates/smoke-hook.yaml`
- Problem: `reconcileStrategy: Revision` on the monorepo GitRepository makes a new chart version for every commit, including changes unrelated to agent-host. Each one is a Helm upgrade for both instances with a post-upgrade smoke that asks for a chat completion. An unrelated merge can therefore end in a rollback when the smoke fails.
- Evidence: plausible: follows from the manifests and Flux's documented behaviour of `Revision`. The Helm history was not checked.
- Fix: use `ChartVersion` and raise the chart version when the chart changes, or give the chart its own source with an ignore list. M

## INF1-12. The offsite backup hides the cause of an unexpected error

- P3, bug, size S
- Where: `projects/home/backup/offsite/offsite_backup.py:944-945`, `:767-776`
- Problem: The generic handler prints "unexpected error (see system journal)" but writes neither the exception type nor a traceback, so the journal has only that line. restic failures likewise report the exit status and drop stderr.
- Fix: print the exception type and the traceback locations, and the last stderr line of restic with credentials masked. S

## INF1-13. `apply-runtime.sh` upgrades a release that Flux owns

- P3, design, size S
- Where: `K/apply-runtime.sh:31`, `K/README.md:35-43`, `docs/KUBERNETES-OPERATIONS.md:52-68`
- Problem: The documents describe the script as the way to apply storage with `kubectl apply`. It then also runs `helm upgrade --install runtime` on the release that belongs to `HelmRelease/runtime`. A storage change can so deploy workloads from the local checkout, and the two owners compete for the release.
- Fix: stop after storage by default and keep the Helm step behind an explicit bootstrap flag. S

## INF1-14. Prometheus Operator logs are always empty in the infra tools

- P3, bug, size S
- Where: `K/mcp-gateway/manifests/catalog.yaml:426-448`, `K/mcp-gateway/test_deploy.py:107`
- Problem: The container is `kube-prometheus-stack`, but the Loki selector asks for `container="prometheus-operator"`. The log tool returns nothing for this service.
- Fix: correct the selector and test that each selector's container is in `containers`. S

## INF1-15. The infra catalog omits agent-host and describes an old setup

- P3, docs, size S
- Where: `K/mcp-gateway/manifests/catalog.yaml` (overview at the top; entries `alertmanager` and `cloudflared`), `K/mcp-gateway/test_deploy.py` (`KubernetesCatalogCoverageTests`)
- Problem: Neither agent-host instance has an entry, so `infra_status` says nothing about them. The coverage test skips Helm charts and does not notice. The text the assistant reads is also old: the station has no metrics (a `station` scrape job exists at `K/observability/values/prometheus.yaml:88`), alerts go to Telegram (they go to the app chat), addresses come from `mcp-gateway.env`, and the tunnel serves the currency webhook (it serves Nexus and the Flux receiver).
- Fix: add the two instances, extend the coverage test to Helm releases, and correct the texts. S

## INF1-18. Installation steps for the VPN and bb containers fail when followed

- P3, docs, size S
- Where: `projects/home/proxmox/vpn/README.md:43`, `:138-143`, `projects/home/proxmox/vpn/install-wireguard.sh:62-82`, `projects/home/proxmox/bb/README.md:23-24`
- Problem: (a) `scp -r .../vpn host:/root/vpn-setup` into a missing directory creates no nested `vpn/`, which the next commands expect. (b) The bb `scp` copies two sources into a directory that does not exist and fails. (c) The WireGuard steps start the installer with an asynchronous `systemd-run` and delete the key and token files at once, while the script reads them only after `apt-get`.
- Fix: create the target directories first, and use `systemd-run --wait` or let the script delete the files. S

## INF1-19. Module READMEs describe behaviour that has changed

- P3, docs, size S
- Where: `K/agent-host/README.md:68`, `:240-246`, `K/wakegrant/README.md:93`, `K/secrets-gateway/README.md:69`, `K/flux/README.md:32-36`, `K/observability/rules/prometheusrule-flux.yaml:49`, `K/README.md:61-63`
- Problem: agent-host: the digest runs at 20:00 with links in its points, while the README says 09:00 with links only in `links`; the API also accepts mcp-gateway and the node, not only smoke pods. wakegrant: the described stub `kubectl` tests are gone. secrets-gateway: the old device is dropped when the new code is created (`device_enroll.py:70-81`), before enrolment succeeds. flux: `app-station-updater` is missing from the table, and `nexus` does not depend on `platform`. The Flux alert tells the operator to run `helm history` in `flux-system`, but releases are stored in their target namespaces. `K/README.md` says the VPN reaches the K3s API, while the management firewall admits only node and pod addresses.
- Evidence: confirmed by comparing each statement with the code. The VPN item is plausible: it relies on the masquerading described in the network docs.
- Fix: correct each statement. S

## INF1-20. `--help` prints source code or needs credentials, and a DNS script fails silently

- P3, bug, size S
- Where: `K/cloudflare_dns.py:63`, `K/external-secrets/deploy.sh:14`, `K/openbao/deploy.sh:15`, `K/openbao/verify.sh:11`, `K/ha-config-sync/bootstrap.sh:15`, `K/currency-bot/nft/apply.sh:15`, `projects/home/cloudflare/heartbeat/deploy.sh:18`
- Problem: `cloudflare_dns.py` without arguments prints nothing and exits 0, because it raises `SystemExit(__doc__)` and the module has no docstring. The shell scripts print fixed line ranges that used to hold comments and now hold code. `openbao/deploy.sh --help` stops earlier with a request for `KUBECONFIG`.
- Fix: put a real usage text in each script, handle `--help` before the environment checks, and exit 2 on missing arguments. S

## INF1-21. Unused version pins and one-off migration scripts remain

- P3, dead-code, size S
- Where: `K/versions.sh:1-5`, `projects/home/proxmox/versions.sh:1-6`, `projects/home/proxmox/backup-before-install.py`, `projects/home/proxmox/test_backup.py`, `projects/home/proxmox/bootstrap-wifi-mapping.sh`
- Problem: Nothing reads the K3S, HAOS, PVE, Matter and Music Assistant pins, nor the Terraform, provider, HAOS and Ubuntu pins of the Proxmox file. The latter repeat literals in `terraform/main.tf`, so an edit of the pin changes nothing. The two scripts are marked "unused in operation" in the README and have no caller except their test.
- Fix: delete the unread pins and the scripts with their test. S

## INF1-22. The Flux variable test accepts variables that Flux does not provide

- P3, tests, size S
- Where: `K/flux/test_flux.py:18-22`
- Problem: `APP_SETTINGS` allows `ROLLOUT_ID`, `CLOUDFLARED_IMAGE`, `WAKE_GRANT_IMAGE` and `CURRENCY_WEBHOOK_URL`. The first three are placeholders that kustomize must replace, and the last is used nowhere. If a new manifest forgets the replacement, the general check still passes and Flux substitutes an empty string. Only a few units have an explicit check (`:870`, `:933`).
- Fix: remove the four names and run the check on the rendered output. S
