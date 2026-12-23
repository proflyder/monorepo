# INF1. Kubernetes and home infrastructure

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Scope: `projects/home/**` except `projects/home/kubernetes/scheduler`, at `ec2d00fc`.

## INF1-01. Traefik refuses the Nexus middleware, so both Nexus routes cannot be built

- P1, bug, size S
- Where: `K/nexus/manifests/ingressroute.yaml:3-15`, `K/nexus/test_deploy.py:72-77`, `.github/actions/nexus-cache/action.yml:40-45`
- Problem: Middleware `nexus-public-limits` sets `buffering` and `rateLimit` in one object. Traefik accepts one type per middleware and fails the router otherwise. Both `nexus-public` and `nexus-admin` use it. CI treats an unreachable Nexus as a notice and downloads from upstream, so the outage stays quiet, and the unit test requires the broken form.
- Fix: split into a body limit and a rate limit middleware, reference both in the two routes, and add a test that every Middleware in the repository has exactly one type. S

## INF1-02. Failed delivery of alerts to the app chat is not reported as such

- P2, bug, size M
- Where: `K/observability/rules/prometheusrule-alertmanager.yaml:15`, `:17`, `:34`, `:36`, `:52`, `K/observability/manifests/external-secret-alertmanager-telegram.yaml:46-71`, `K/observability/test_prometheusrule.py:159-185`
- Problem: Both delivery alerts exclude `integration="webhook"`, meaning the heartbeat. The only alert channel, `chat`, is now a webhook too, so the two rules can never fire. A broken chat webhook is counted by `HeartbeatPingFailing`, which blames the external heartbeat, and only after four failures in 30 minutes.
- Fix: separate the receivers by the receiver label of the Alertmanager metrics (check that the pinned version exports it) and send chat failures through a path other than chat, for example by withholding the heartbeat. M

## INF1-03. A missing backup of CT 103 never raises an alert

- P2, bug, size S
- Where: `K/observability/rules/prometheusrule-backups.yaml:27-29`, `projects/home/backup/pve/backup_metrics.py:141`, `K/observability/test_prometheusrule.py:99`
- Problem: The `absent()` rule lists guests 100, 101 and 102. The nightly job also covers CT 103 (bb server, `docs/STATE.md:16`). The exporter emits a series only for a guest that has an archive, so if CT 103 leaves the job or its archives are gone, the series disappears and nothing fires.
- Fix: add 103 to the rule and the test. Better, let the exporter emit 0 for every existing guest without an archive. S

## INF1-04. The station updater marks a good release as failed when Home Assistant is away

- P2, bug, size M
- Where: `K/station-updater/station_updater.py:350`, `:384-401`, `:406-440`, `K/station-updater/README.md:17-19`
- Problem: `watch_stability` treats a Home Assistant request error like an unavailable station. An outage over 30 s during the 90 s watch marks the installed version as failed. A long outage while waiting for the offer, or a failure to write the motion allow list, does the same. The README says only a rollback or an unavailable station does it.
- Fix: do not count transport errors as station state, and add to the failed set only on a rollback or a station that Home Assistant itself reports as unavailable. M

## INF1-05. The updater's failed set is kept too long and can be cleared by a restart

- P2, bug, size S
- Where: `K/station-updater/station_updater.py:423-466`, `K/station-updater/manifests/monitoring.yaml:51`
- Problem: (a) A newer successful install does not remove older failed versions, so `StationFirmwareInstallFailed` stays on until someone presses the button. (b) If the first button read after a pod start is `unavailable`, that value becomes the baseline. The next read returns the old press time, which counts as a new press: the failed set is cleared and a rolled-back release is installed again.
- Fix: drop versions not newer than the installed one after a success, and never store `unknown` or `unavailable` as the baseline. S

## INF1-06. Vaultwarden sync reports an item as unchanged after its attachments were lost

- P2, bug, size S
- Where: `K/vaultwarden/sync_openbao.py:187-229`
- Problem: The item is saved with its new `_digest`, the old attachments are deleted, and only then are the new ones uploaded. If an upload fails, the next run sees a matching digest and skips the item. Long values stay missing from the copy.
- Fix: write the digest in a last edit after the uploads, or compare the attachment names as well. S

## INF1-07. Vaultwarden sync removes the recovery keys from the bootstrap item

- P2, bug, size S
- Where: `K/vaultwarden/sync_openbao.py:96-118`, `K/vaultwarden/README.md:81-83`
- Problem: `bootstrap()` runs when either `init.json` or `seal.key` is on disk and replaces the whole item. With only `seal.key` present, the recovery keys and the init JSON disappear from the copy. The README promises that missing files leave the item alone.
- Fix: keep the existing value of every field whose source file is missing. S

## INF1-08. Changes to assistant prompts do not reach the running assistant

- P2, bug, size M
- Where: `K/agent-host/personal/kustomization.yaml:13-26`, `K/agent-host/work/kustomization.yaml:12-19`, `K/agent-host/chart/templates/deployment.yaml:22-27`, `solutions/agent-host/crates/agent-host/src/reload.rs:161-170`, `solutions/agent-host/crates/agent-host/src/cli_stream/mod.rs:58`
- Problem: The persona, context and channel prompts are read once at start. `ConfigReload` compares only `agent.yaml`. The ConfigMap name has no hash and the pod template has no checksum, so a merge that changes only a prompt file is reported as deployed while the old text stays in use until an unrelated restart.
- Fix: include the prompt and skill files in the revision that `ConfigReload` compares and restart when idle. M

## INF1-09. App and Telegram prompts contradict the persona on alarms and timers

- P2, bug, size S
- Where: `K/agent-host/personal/instance/prompts/app.md:9`, `K/agent-host/personal/instance/prompts/telegram.md:9`, `K/agent-host/personal/instance/persona.md:3`, `K/agent-host/personal/instance/agent.yaml:83-96`, `:133`, `:140`
- Problem: Both channel prompts end with "do not touch alarms and timers through MCP". The persona tells the model to set them only through the `infra` MCP tools, and both channels get the `time` toolset. The host joins the texts into one prompt, so the model may refuse a request it has the tools for.
- Fix: delete the sentence from both files. S

## INF1-10. Every merge to develop upgrades both agent-host releases and runs a model turn

- P2, design, size M
- Where: `K/agent-host/flux/base/helmrelease.yaml:15`, `:27-35`, `K/agent-host/chart/templates/smoke-hook.yaml`
- Problem: `reconcileStrategy: Revision` on the monorepo GitRepository makes a new chart version for every commit, including changes unrelated to agent-host. Each one is a Helm upgrade for both instances with a post-upgrade smoke that asks for a chat completion. An unrelated merge can therefore end in a rollback when the smoke fails.
- Evidence: plausible: follows from the manifests and Flux's documented behaviour of `Revision`. The Helm history was not checked.
- Fix: use `ChartVersion` and raise the chart version when the chart changes, or give the chart its own source with an ignore list. M

## INF1-11. The offsite backup leaves staging data and a restic lock after a kill

- P2, bug, size S
- Where: `projects/home/backup/offsite/offsite_backup.py:669-672`, `:767-776`, `:896-926`, `projects/home/backup/offsite/offsite-backup.service:12`
- Problem: Staging is removed only by `finally` blocks, which do not run on the SIGTERM sent at `TimeoutStartSec=2h` or on power loss. No later run removes old `offsite-*` directories or calls `restic unlock`. The directories fill the disk, and a leftover exclusive lock can block `forget` and `prune`. The restic calls have no timeout of their own, so a stalled upload is what leads to the kill.
- Evidence: confirmed by reading for the staging part. The lock effect is plausible, because restic ignores some stale locks.
- Fix: remove old `offsite-*` directories at start, turn SIGTERM into an exception, give restic a timeout below the unit's, and run `restic unlock` first (it removes only stale locks). S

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
