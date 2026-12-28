# Operations

Facts: `STATE.md`; K3s: `KUBERNETES-OPERATIONS.md`; network: `NETWORK.md`;
secrets and access: `SECRETS.md`, `WORKSTATION.md`. Module commands live in the
module README (table below); this page has the shared entry points and what no
README covers.

## Entry point: `mise tasks`

`mise tasks` lists the local tasks. Deployable units and their rollback live in
`platform/ci/units.mjs` (`deploy` and `rollback`); `mise run units` lists them.

```bash
mise run deploy scheduler --dry-run
mise run deploy scheduler,ha-bridge --yes --watch
mise run deploy:status scheduler --live
mise run rollback scheduler
```

To pull the latest images right away: `gh workflow run deploy-now.yml`
(`-f unit=...`) or a POST to the Flux Receiver (`flux/README.md`).

`with-kube-tunnel.sh` refuses to run without an explicit `KUBECONFIG` and checks
that its server is `https://127.0.0.1:16443` (the marker of the home kubeconfig;
the tunnel itself uses a free port per call), so bare `kubectl` and
`~/.kube/config` are never used. `--live` takes the admin kubeconfig from
OpenBao through fnox (profile `kube`) and opens the tunnel itself. `rollback`
only prints the plan and exits non-zero for `forward-only` units.

Backups use the registry `platform/ops/backups.mjs`: `mise run backup:list`,
`backup:status`, `backup:now <id>`, `backup:verify`. `backup:now` runs only the
target's documented command; a UI-only target (HA backup) prints `manual`.
`backup:status` compares the last success of every item (each guest archive, the
offsite metric, both bb files, the OpenBao CronJob) with a 30 hour limit, copies
of T3 threads with 3 days, the same as the alerts, and fails on a missing or older one. Cluster targets take
the admin kubeconfig through fnox and the tunnel, like `mise run kubectl`.
Restore is not automated; the output names the `restore_doc`.

## App tokens and the service token

`mise run admin:service-token-init` creates `service_token`,
`service_token_previous` and `app_tokens` if missing.
`mise run admin:app-token-bootstrap` issues the owner token into a 0600 file
(the path is printed, the token is not); `-- --rotate-service` rotates the
service token.

- Bootstrap is repeatable. The owner token is issued once; a rerun compares the
  file with the seed and changes nothing; a lost file needs an explicit
  `--rotate-owner`. The new token goes to a temporary 0600 file that is renamed
  only after the CAS write to OpenBao succeeds.
- Then: ExternalSecret force-sync waiting for a new `refreshTime` and the actual
  Secret values, scheduler restart, checks of the Secret, of
  `-service-token-sha256` in the scheduler pod and of the owner hash in
  `app_tokens`. Without `--rotate-service` no service restarts.
- With `--rotate-service` the old token moves to `service_token_previous`;
  `scheduler-auth`, `phone-push`, `mcp-gateway-scheduler` and `intercom` sync;
  the existing deployments `phone-push`, `mcp-gateway`, `intercom`,
  `ha-control`, `ha-bridge`, `ha-scenario` restart (missing ones are skipped
  with a message; voice-proxy rereads its token file itself). Then
  `service_token_previous` becomes `""`, followed by a sync and a scheduler
  restart. An interrupted rotation (previous not empty) is finished on the next
  run without a second rotation.
- The preflight, before any change, requires `deployment/voice-proxy` to mount
  `scheduler-auth#service_token` (volume `scheduler`) and searches the
  `home-assistant` Secrets/ConfigMaps (except ESO-derived ones) for the legacy
  value. `--skip-preflight` bypasses it.

Consumers of the legacy app token («Мама») that stay as they are: HA
`secrets.yaml` `scheduler_bearer` (`rest_command.scheduler_rpc`, app RPC only),
old APKs, `secrets/home/scheduler.token` and the fnox profile `ingress`, the
scenario seed and manual e2e.

## secrets-gateway first enable

Owner steps; never print secrets or codes:

1. `mise run admin:openbao-bootstrap` (policy and
   `auth/kubernetes/role/secrets-gateway`, audience `secrets-gateway`).
2. Merge; Flux rolls out the pod. If the merge lands before step 1 the pod stays
   Pending and Kustomization `app-secrets-gateway` NotReady; other apps are
   fine.
3. Force-sync ESO, wait for the pod, check the Secret:
   ```bash
   mise run kubectl -- -n home-assistant annotate externalsecret secrets-gateway \
     force-sync="$(date +%s)" --overwrite
   mise run kubectl -- -n home-assistant wait --for=condition=Ready \
     externalsecret/secrets-gateway --timeout=120s
   ```
4. Install the CI APK (android-distribute) after the new server is up:
   `/v1/device/*` exists only after step 2, and an older APK cannot do step-up.
5. Enroll the phone: `mise run admin:secrets-device-enroll` writes a 15-minute
   one-time code to `secrets/local/secrets-gateway/device-enroll.txt` (0600).
   In the app: System, Secrets, the enroll card above the list; afterwards the
   device is managed from the screen menu. Check reveal/update, then delete the
   code file. Revoke without the phone: `-- --revoke`.
6. Remove the unused legacy file:
   `mise run kubectl -- -n home-assistant exec deploy/secrets-gateway -- rm -f /state/last-totp-step`.

Only after a successful enrollment and reveal/update check delete the legacy
path `secret/k8s/home-assistant/secrets-gateway` (TOTP is no longer used).

The Secret must hold only `service_token`; the pod runs as SA `secrets-gateway`
with projected audience `secrets-gateway` (`automountServiceAccountToken:
false`) and no root/operator token. The service keeps no
state on disk. `--revoke` deletes the key from OpenBao; the service reads
it on every request, so revocation works without a restart. The route
`secrets.<HOME_DOMAIN>` uses Traefik and wildcard TLS; the DNS record is created
once by hand. Checks and rollback:
`projects/home/kubernetes/secrets-gateway/README.md`; API and step-up:
`solutions/secrets-gateway/README.md`.

## agent-host assistants

Instances `work` and `personal`. `mise run assistant:login <instance>` re-logs
the CLI (or `/login` in Telegram); `mise run assistant:cli <instance>` opens an
interactive CLI in the pod with the same environment as turns. Details:
`projects/home/kubernetes/agent-host/README.md`.

## Where module commands live

| Topic | Document |
|---|---|
| VPN (ocserv, client certificates, WireGuard, port forwarding) | `projects/home/proxmox/vpn/README.md` |
| bb server (CT 103), plugins, database backup | `projects/home/proxmox/bb/README.md` |
| OpenBao | `projects/home/kubernetes/openbao/README.md` |
| External Secrets Operator | `projects/home/kubernetes/external-secrets/README.md` |
| Flux, pins, first install | `projects/home/kubernetes/flux/README.md` |
| HTTPS ingress, Cloudflare DNS | `projects/home/kubernetes/ingress/README.md` |
| Vaultwarden | `projects/home/kubernetes/vaultwarden/README.md` |
| ha-config-sync (ha-voice delivery) | `projects/home/kubernetes/ha-config-sync/README.md` |
| MCP gateway, voice route, bb bridge | `projects/home/kubernetes/mcp-gateway/README.md` |
| scheduler, ha-bridge, ha-scenario, scenario seed | `projects/home/kubernetes/scheduler/README.md` |
| intercom | `projects/home/kubernetes/intercom/README.md` |
| secrets-gateway | `solutions/secrets-gateway/README.md`, `projects/home/kubernetes/secrets-gateway/README.md` |
| wakegrant | `projects/home/kubernetes/wakegrant/README.md` |
| currency-bot | `projects/home/kubernetes/currency-bot/README.md` |
| agent hub relay | `projects/home/kubernetes/agent-hub/README.md` |
| voice runtime (STT/TTS, voice-proxy) | `projects/home-assistant/deploy/README.md`, `KUBERNETES-OPERATIONS.md` |
| agent-host assistants | `projects/home/kubernetes/agent-host/README.md` |
| voice, phrases, profile | `projects/home-assistant/ha-voice/README.md` |
| Windows PC | `projects/home/windows-pc/README.md` |
| logon provider | `solutions/windows-logon-provider/README.md` |
| Android, App Distribution, manual release | `projects/mobile/android/README.md` |
| BLE gateway | `projects/station/ble-gateway/README.md` |
| wake events and the model | `projects/station/tools/wakeword-personalize/README.md`, `WAKE-WORD.md` |
| offsite backup | `projects/home/backup/offsite/README.md` |
| copies of T3 threads | `projects/home/backup/t3/README.md` |
| code-index | `solutions/code-index/README.md` |
| tests | `TESTING.md` |

## Copies of T3 threads

Get a copy from the K3s node or from Google Drive
([commands](../projects/home/backup/t3/README.md#get-a-copy-for-a-restore)) and
[restore it on the Mac](../projects/home/node/THREAD-BACKUP.md#restore). It needs
the private key from the owner's password manager.

## code-index

Code search for agents, installed per user on macOS arm64 or Linux x86_64:

```bash
solutions/code-index/install.sh install
solutions/code-index/install.sh rollback
code-index project add <path>
code-index doctor
```

`install` also updates. `uninstall` keeps the indexes, `uninstall --purge` does
not. Details: `solutions/code-index/README.md` (Installing).

## Access

```bash
adb connect 192.0.2.13:5555
ssh -i ~/.ssh/home-lab/station_ed25519 root@192.0.2.13
ssh -F ~/.ssh/home-lab/config pve|k3s|haos
```

Real addresses: `secrets/NETWORK.md`. Never forward
`8123/8095/8099/6053/6638` or `80/443` on the router.

CT 102 (VPN): run anything that restarts ocserv, nftables, ssh or the network
detached (`pct exec 102 -- systemd-run --unit=<name> <command>`, then
`journalctl -u <name>`). A synchronous run cuts off an owner connected through
ocserv `full`.

## Android updates through App Distribution

The app updates itself from Firebase App Distribution, but a human confirms the
install. First run on the phone: Settings, System, Check for updates; sign in
with the Google account invited to the `admins` tester group (App Distribution
keeps the sign-in; the app never sees the password); when a version with
release notes appears, tap Update and allow installs from this source. After
that the check runs when the app comes to the foreground, at most once every 6
hours; the settings row checks at once. There are no automatic installs.
Details: `projects/mobile/android/README.md` (In-app updates).

## Checks

```bash
mise run test
mise run test:e2e
STATION_E2E_MUTATE=1 mise run test:e2e
STATION_E2E_AUDIO=1 mise run test:e2e
mise run kubectl -- -n flux-system get configmap home-app-images -o yaml
mise run admin:ingress-verify
```

`test:e2e` is live HA/BLE, read-only by default, and needs `HA_URL` and
`HA_TOKEN`.

App rollback is a revert commit in `develop`, never `kubectl rollout undo`; the
emergency path with pins is in
`projects/home/kubernetes/flux/README.md` (Rollback). `app-ha-executors` is one Kustomization for the
scheduler, `ha-bridge`, `ha-control` and `ha-scenario`; modes and replicas are
in Git, drills use `flux suspend` plus `deploy.sh` (scheduler README).
`app-voice-runtime` is `HelmRelease/runtime` with `remediation.strategy:
rollback`; the emergency path is `helm rollback runtime <revision>`.

Never run a second writer for HA, MA or SQLite: one Deployment, one replica,
Recreate. Helm rollback does not roll back state.

## External heartbeat (dead-man switch)

Alertmanager's `Watchdog` pings the Cloudflare Worker `solutions/heartbeat`
(contract in its README). Worker values live in `secrets/home/heartbeat.env`
(`CLOUDFLARE_ACCOUNT_ID`, `CLOUDFLARE_API_TOKEN`, `KV_NAMESPACE_ID`,
`PING_TOKEN`, `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`); Alertmanager reads the
URL and token from OpenBao `secret/k8s/monitoring/heartbeat`. Deploy with
`mise run admin:heartbeat` (`-- --secrets` also pushes Worker secrets), then
force-sync ExternalSecret `alertmanager-telegram` in `monitoring`.

Rotating `PING_TOKEN`: env, `admin:heartbeat -- --secrets`, OpenBao write.
Changing the Telegram bot: the same plus
`secret/k8s/home-assistant/assistant-telegram` and
`secret/k8s/agent-host-personal/telegram`, so heartbeat, mcp-gateway reports
and the personal assistant stay on one bot. Outage test: silence only
`Watchdog`:

```bash
mise run kubectl -- -n monitoring exec alertmanager-monitoring-alertmanager-0 -c alertmanager -- \
  amtool silence add alertname=Watchdog --duration=25m \
  --comment="heartbeat outage test" --alertmanager.url=http://127.0.0.1:9093
```

After `GRACE_SECONDS` plus a cron tick the "home is silent" alert arrives; the
first ping after the silence expires sends recovery.

"Home is silent" also arrives when Alertmanager works but cannot deliver to the
app chat: `AlertmanagerFailedToSendAlerts` inhibits `Watchdog`, because an alert
about a broken chat cannot go through that chat. Check the Alertmanager log and
`mcp-gateway` first.

## Station and Pulsar

```bash
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh status'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh log 100'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh restart'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh disable'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh enable'
```

`disable` returns to `maind`, `enable` to Pulsar.

Rollback to `pulsar.prev` happens only on the station, never through CI (the
updater only offers newer versions), and atomically, not over the running file:

```bash
adb -s 192.0.2.13:5555 shell 'cd /data/pulsar && cp -p pulsar.prev pulsar.rollback && mv pulsar.rollback pulsar && /data/pulsar/ctl.sh reload'
```

`mise run rollback pulsar` prints this command without touching the station.
With the Bluetooth-mode scripts (`supervise.sh`/`ctl.sh` from the installer)
`/data/pulsar/ctl.sh rollback` is shorter: under the same lock it hands
Bluetooth back to the stock `bluealsa-aplay` and installs `.prev`. The command
above is also safe: before starting another binary the supervisor runs
`ctl.sh bt-restore` and starts nothing on error (contract:
`projects/station/pulsar/docs/bluetooth.md`).

Local endpointing is the key `local_endpointing=` in
`/data/pulsar/state.conf` (default `1`); it survives HA updates, `deploy.py`,
rollback and reboot. To turn it off set `local_endpointing=0` with Pulsar
stopped (`ctl.sh reload --stop`, edit, `ctl.sh reload`), and HA alone ends the
phrase. What ended each run: `grep 'listening ended by'` in the Pulsar log.
`PULSAR_LOCAL_ENDPOINTING=0`/`1` on the process overrides the file for one run.

Returning to stock (`ctl.sh disable` or a crash loop) reopens
`quasar-server :31116` without auth; close the port with an INPUT rule first.
StationCancel without speech is HA config, not the binary.

The wake word model changes separately from the binary; the current model and
rollback profiles are in `STATE.md`. Roll back to a profile (substitute the HA
LAN address):

```bash
mise run secrets:exec -- -P station exec -- \
  python3 projects/station/tools/wakeword-personalize/deploy.py \
  --ha-url http://192.0.2.28:8123 \
  --profile projects/station/configs/wakeword-v28.json
```

After a Pulsar restart MA reconnects by itself in about 3 s. If
`media_player.iandeks_stantsiia_midi` stays `unavailable`, restart the MA add-on
once (`hassio.addon_restart`, `addon: d5369777_music_assistant`), not HA.

### Pulsar release and deploy

This is the full procedure; versioning: decision 60, update source:
`projects/station/pulsar/RICARDO.md`.

1. A normal PR, squash after a green `ci-ok`; never edit `VERSION` by hand. The
   PR only builds; the merge builds again and publishes
   `ghcr.io/proflyder/pulsar-firmware:<version>` and `latest` with provenance.
2. `station-updater` in K3s sees the new version in
   `ImagePolicy/pulsar-firmware` (scan every 10 minutes, immediately after a
   merge through the Receiver), installs it with HA `update_entity` plus
   `update.install`, and waits for `installed_version == version` and 90 s of
   stability. Log: `mise run kubectl -- -n home-assistant logs deploy/station-updater`.
3. To install now: the HA button `input_button.station_firmware_update` (it also
   clears the failed mark) or `gh workflow run deploy-now.yml`.
4. A broken release: a revert commit in `develop` (see Rollback below) or
   `deploy-services.yml` with `pulsar` checked. `station-updater` keeps the
   failed mark in `ConfigMap/station-updater-state`, so after a pod restart it
   does not reinstall a release the station rolled back.

Upstream sync is by patch; see `AGENTS.md` (nested upstream repositories).

## Station egress and quarantine

```bash
adb -s 192.0.2.13:5555 shell 'iptables -S EGRESS_GUARD; ip6tables -S EGRESS_GUARD6'
adb -s 192.0.2.13:5555 shell /data/quasar/egress-guard.sh
adb -s 192.0.2.13:5555 shell /data/quasar/egress-guard-off.sh
adb -s 192.0.2.13:5555 shell /data/quasar/yandex-block.sh
```

Policy: `SECURITY.md` (station egress guard).

## GHCR artifacts and CI releases

PR CI only builds and tests; a merge into `develop` builds the affected units and
publishes versioned artifacts (decision 79). Workflow map: `TESTING.md` (CI).

- `publish-oci.sh` refuses to overwrite an existing version tag with different
  content: that merge job goes red and needs a commit under the unit's paths or
  a `VERSION` floor bump. A broken published tag is fixed only by an explicit
  rebuild (`replace_artifacts`).
- A native unit releases only when its own paths change (`publish_when`,
  otherwise `paths`). Shared inputs (`MODULE.bazel`, `Cargo.lock`,
  `platform/mise-tasks/**`, `_native.yml`) rebuild and test the unit but do not
  publish or deploy it; otherwise the bytes would change without a version bump.
- Honest rebuild: Actions, `deploy-services.yml` on `develop`. Group checkboxes
  are defined in `platform/ci/rebuild.mjs`; the `units` field takes exact ids.
  A native rebuild keeps the version of the unit's last change;
  `replace_artifacts` lets the new bytes replace that tag;
  images get the current `develop` `1.0.<N>` tag again (Flux sees the new digest
  through `digestReflectionPolicy: Always`).
- Only develop paths publish: `_unit-publish.yml` and `_native-release.yml` are
  called from `_deploy-home.yml` and `deploy-services.yml`, and their publish
  jobs run under `github.ref == 'refs/heads/develop'`; PR CI has no
  `packages: write` or `attestations: write` (`publishPermissionProblems`,
  `mise run ci:units`).

### Rollback

Roll back a service or firmware with a revert commit in `develop` through a
normal PR: the merge publishes a new version with the old code and Flux and
`station-updater` install it like any release. Versions only grow; you cannot
"go back to an old tag". A hand edit of a pin in `deploy/home-apps`
(`pins/home-app-images.yaml`) lasts until the next Flux scan:
`ImageUpdateAutomation` rewrites it with the newest `ImagePolicy` tag within 10
minutes.

What shipped: the summary of the `images / <unit>` job in the `deploy-home` run,
the Flux commit in `deploy/home-apps`, ConfigMap `home-app-images`, and for the
`runtime` release `mise run helm -- -n home-assistant history runtime`.

Cleanup: `_cleanup.yml` (jobs `ghcr` and `fad`), triggered by `cleanup.yml`
(daily) and `cleanup-manual.yml` (`dry_run` defaults to `true`). The policy is
in the scripts; a local dry run uses fixtures:

```bash
node platform/ci/ghcr_cleanup.mjs \
  --fixture platform/ci/testdata/ghcr-versions.json --now 2026-11-04T00:00:00Z
node platform/ci/fad_cleanup.mjs \
  --fixture platform/ci/testdata/fad-releases.json --now 2026-11-04T12:00:00Z
```

`ghcr` never deletes digests referenced by the pins in `deploy/home-apps`
(`pins/home-app-images.yaml`, read through the API; cleanup fails without it) or
the highest tag of each `ImagePolicy`
(`flux/image-automation/policies/images.yaml`). `ghcr` needs the
`GHCR_CLEANUP_TOKEN` secret for deletion; `fad` needs the Firebase App
Distribution Admin role on the service account and the OpenBao OIDC role
`android-cleanup` (`configure.py`, applied by `mise run admin:openbao-bootstrap`).
Attestations are untagged versions behind a `sha256-...` index, so the cleanup
reads the kept indexes from the registry and keeps what they list; an unreadable
index stops the run.

## Reboot

```bash
ssh -F ~/.ssh/home-lab/config pve 'qm reboot 100'
ssh -F ~/.ssh/home-lab/config pve 'qm reboot 101'
```

VM 100 is HAOS, 101 is K3s. After a reboot check HA, K3s pods, Grafana, HTTPS
ingress, Sendspin and Pulsar. Emergency access to PVE is LAN/Wi-Fi.

## Backup

Proxmox: nightly vzdump `nightly` (04:00), storage `backup`.

```bash
ssh -F ~/.ssh/home-lab/config pve 'pvesh get /cluster/backup; pvesm list backup | tail'
ssh -F ~/.ssh/home-lab/config pve 'vzdump 101 --storage backup --mode snapshot --compress zstd'
ssh -F ~/.ssh/home-lab/config pve 'qmrestore /mnt/pve/backup/dump/<archive> <new-vmid> --storage local-lvm'
```

A test restore goes to a new VMID without network (`--unique`, disable `net0`),
never over the live VM. HA full backup: HA UI/Supervisor (automatic encrypted
backup at 03:30, 3 copies). K3s: `KUBERNETES-OPERATIONS.md`, `REBUILD.md`. Never
delete `/srv/k3s/volumes/*`, `/srv/k3s/recovery`, `secrets/` or `backups/`.

### Offsite backup (Google Drive and restic)

On the K3s node, `offsite-backup.timer` at 04:45 runs restic to
`rclone:gdrive:home-offsite-v2` (scope `drive.file`: rclone sees only files of
its own OAuth client). Design, limits, retention and restore:
`projects/home/backup/offsite/README.md`. Install with
`mise run admin:offsite-install`; check with `mise run backup:status
offsite-restic` and `backup:verify offsite-restic --yes`.

Private inputs: OpenBao `secret/infra/backup` (`offsite/*`, fnox profile
`offsite`); the files `home/offsite-rclone.conf` and
`home/offsite-gdrive-client.env` come through `mise run secrets:file`. A new
OAuth token: `rclone authorize drive <base64 JSON {"client_id","client_secret","scope":"drive.file"}>`,
build `[gdrive]` in `offsite-rclone.conf`, reinstall. A new client means a new
repository (drive.file cannot see another client's files).
