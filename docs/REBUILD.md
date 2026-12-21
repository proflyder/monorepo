# Rebuild

Current configuration: `STATE.md`; install: `INSTALL-PROXMOX.md`; K3s:
`KUBERNETES-OPERATIONS.md`.

## Recovery kit

Private, outside Git:

- PVE guests: nightly vzdump on the backup SSD (`/mnt/pve/backup`).
- Offsite restic to Google Drive (`rclone:gdrive:home-offsite-v2`): OpenBao
  raft snapshot, scheduler and currency-bot SQLite, the ha-bridge ledger, the HA
  backup, `bb server export`. The restic password and the HA backup key are in
  the password manager.
- Secrets (SSH keys, TF state, Wi-Fi profile, kubeconfig, private values,
  VPN CA and client certificates): OpenBao `secret/infra/*` (`SECRETS.md`); on
  a new machine run `mise run setup` (`WORKSTATION.md`). ISO and install
  settings: `local-data/proxmox-install/`.
- Station: `local-data/local/backups/`, `local-data/local/snapshots/station/`
  (`/data`, `/etc`, originals, wake word models).
- OpenBao recovery keys and seal key: Bitwarden `Home recovery` (the restic
  password is there too).

Check SHA-256 and `quick_check`/`integrity_check`. Never publish.

## 1. Losing PVE or its disk

If the backup SSD survived: after installing PVE mount `/dev/sda1`
(`pve-backup`) at `/mnt/pve/backup`, add storage `backup` and restore the guests
whole: `qmrestore <vzdump-qemu-100-…> 100`, the same for 101,
`pct restore 102 <vzdump-lxc-102-…>`, `pct restore 103 <vzdump-lxc-103-…>`.
That is faster than steps 4 to 8; then run the checks in section 5.

1. Install PVE per `INSTALL-PROXMOX.md`; the disk is wiped.
2. Restore SSH keys, network, timezone, storage, `vmbr0`.
3. Restore the Terraform state and private tfvars; `terraform plan`, then apply.
4. Create VM 100/101 with the same resources and MAC/static IP.
5. Restore HAOS and K3s (below).
6. Return the Wi-Fi profile and `home-uplink`; check the Ethernet fallback.
7. Recreate CT 102 `vpn` with the scripts in `projects/home/proxmox/vpn/`;
   restore users and client certificates from OpenBao or issue new ones; check
   `443/tcp+udp`.
8. Restore CT 103 `bb` from vzdump or recreate it (section 4a).
9. Check HA, MA, Grafana, HTTPS ingress, voice, VPN, bb.

### 1a. Offsite copy (Google Drive and restic)

If the local backup SSD is gone together with PVE, the source is the encrypted
offsite copy in the owner's Google Drive (`home-offsite-v2`). You need the
restic password from the password manager and access to the Google account (a
new `rclone authorize`, see `OPERATIONS.md`); without the password the copy is
unreadable.

```bash
export RCLONE_CONFIG=/path/to/rclone.conf
export RESTIC_REPOSITORY='rclone:gdrive:home-offsite-v2'
export RESTIC_PASSWORD='...'
restic snapshots
restic check --read-data-subset=5%
restic restore latest --target /srv/offsite-restore
cat /srv/offsite-restore/MANIFEST.json
```

Then: `openbao/*.snap` goes into the OpenBao restore (section 6), but
`openbao-seal` and the recovery keys are not in the offsite copy; they exist only
in the separate offline copy. For `sqlite/scheduler.db` and
`sqlite/currency_bot-*.db` stop the writer, put the file in the PVC and run
`PRAGMA integrity_check`. `ha-bridge/ledger.json` goes to the ha-bridge PVC,
`home-assistant/backup_*.tar` to HA onboarding, `bb/bb-server-export.tar` to the
bb server (section 4a). Details: `projects/home/backup/offsite/README.md`.

## 2. HAOS

1. Install HAOS VM 100: UEFI, 2 vCPU, 4 GiB, 32 GiB.
2. Restore a supported HA backup through Supervisor onboarding.
3. Check `internal_url`, trusted proxy, MFA, the MA/Matter add-ons.
4. MA data: `/mnt/data/supervisor/apps/data/d5369777_music_assistant`; Matter:
   `core_matter_server`.
5. Check the MA integration, the Sendspin player, alarm media URLs.
6. Never run HA Container in parallel with HAOS.

## 3. K3s

1. VM 101: Ubuntu 24.04, 12 GiB, 200 GiB, static IP, MAC from the private tfvars.
2. Install the same K3s version; data-dir `/srv/k3s/runtime`.
3. Stop K3s before restoring the datastore.
4. Return the SQLite cluster snapshot, token, TLS/creds, config.
5. Return `/srv/k3s/volumes/*` before Pods start.
6. Images are public GHCR packages by digest from the pins (units in
   `platform/ci/units.mjs`). If the packages are gone, run `deploy-services.yml`
   or import OCI archives
   (`sudo k3s ctr images import --platform linux/amd64 <archive>`).
7. Restore OpenBao: raft/backups PVs, Secret `openbao-seal`, recovery keys from
   Bitwarden; check auto-unseal and login. If the PV is lost, start an empty
   OpenBao and restore a snapshot (section 6).
8. Bootstrap Flux (`mise run admin:flux-bootstrap`): `GitRepository`,
   Kustomizations and HelmReleases apply the platform, observability and
   workloads; PV/PVC via `apply-runtime.sh` (`KUBERNETES-OPERATIONS.md`, Runtime
   chart); OpenBao by hand.
9. Check pods, PVs, Grafana, HTTPS ingress, ExternalSecrets and voice endpoints.

Without the server token the datastore cannot be restored. Never replace a
fresh assistant CLI login (`/data/cli-config` on the agent-host PVC) with an old
copy.

## 4. Station

- ADB/SSH: LAN only; key `~/.ssh/home-lab/station_ed25519`, emergency password
  in OpenBao `secret/infra/station/access#ssh_root_password`.
- Pulsar: `/data/pulsar`; the binary is
  `ghcr.io/proflyder/pulsar-firmware:<version>` (installed by `station-updater`
  or `pulsar-install`); rollback is `pulsar.prev` (`OPERATIONS.md`).
- Wake word: baseline v1 in `artifacts/wakeword/ricardo-v1/`; personal models
  in the private `local-data/wakeword/model-registry/ricardo/`, installed
  model-only with the profile `projects/station/configs/wakeword-personal.json`
  through `deploy.py`. Versions and rollback: `WAKE-WORD.md`.
- A factory reset wipes `/data`, root, SSH, OTA block and guard. Only with
  agreement and a spare station.
- After recovery check ESPHome entities, wake word, HA pipeline, Sendspin,
  MA/Spotify, egress guard, BLE gateway.

## 4a. bb server (CT 103)

Full install: `projects/home/proxmox/bb/README.md`.

1. With a vzdump of CT 103, restore it to the same CTID:
   `pct restore 103 <vzdump-lxc-103-…> --storage local-lvm --unprivileged 1`,
   then `pct start 103`. Check `pct config 103`: static IP and MAC from
   `secrets/NETWORK.md`, `startup order=3,up=30,down=60`, timezone.
2. Without a dump: `create-lxc.sh` with the address and MAC from the private map,
   then `install-bb.sh`. Enroll again only if bb data is lost; never save the
   one-time command from the UI.
3. Check the user bus and user unit: `loginctl show-user bb -p Linger`, and
   `systemctl --user` as `bb` must see `bb-host-daemon-*`.
4. SQLite: `/var/backups/bb/bb.db` is a consistent copy taken before vzdump; the
   live database follows `BB_DATA_DIR` in `/etc/bb-backup/env`. For both,
   `sqlite3 <db> 'PRAGMA integrity_check;'` must print `ok`. Next to it is
   `bb-server-export.tgz`, a full `bb server export` (bb.db, auth secret,
   plugins, attachments) from the same 03:30 timer.
5. If vzdump and `/var/backups/bb` are both lost, restore from the offsite copy
   (section 1a): `restic restore`, then `bb/bb-server-export.tar`, then
   `gzip -c bb-server-export.tar > bb-server-export.tgz`, then
   `bb server import bb-server-export.tgz --data-dir <dir>`, then
   `bb server allow-connect`. Stop the old server before importing. `bb.db`
   alone is not enough.
6. Check `bb machine list`, access to `<handle>.getbb.app`, threads and plugins.
   If the host key or identity does not match, enrollment refuses to overwrite
   someone else's data dir; do not delete the directory blindly, compare
   `host-id` first.
7. Fallback to a VM: if LXC gives no working user bus or the service does not
   survive a reboot, bring up a Debian 13 VM, rerun `install-bb.sh` and move the
   server with `bb server move --to <vm> --check`, confirmed by the owner.

## 5. Checks

```bash
curl -fsS -o /dev/null -w 'HA %{http_code}\n' http://192.0.2.28:8123/
curl -fsS -o /dev/null -w 'MA %{http_code}\n' http://192.0.2.28:8095/
curl -fsS -o /dev/null -w 'Grafana %{http_code}\n' http://192.0.2.27:30300/api/health
ssh -F ~/.ssh/home-lab/config k3s 'sudo -n k3s kubectl get pods -A'
```

Also check a host/VM reboot without Ethernet, HTTPS ingress, voice,
alarm/stop/resume, Spotify/MA. A full disaster restore on spare hardware has not
been done; a reboot test does not replace it.

## 6. Restoring OpenBao and the scheduler

Drills run on a temporary local rig (Docker/Colima on the Mac) and change
nothing live. Live is only read: snapshot, ExternalSecret, synced Secrets,
`ListSchedules`.

### OpenBao from a raft snapshot

```bash
mise run kubectl -- -n openbao create job --from=cronjob/openbao-raft-snapshot snapshot-manual
projects/home/kubernetes/openbao/restore_drill.py \
  --ssh-config ~/.ssh/home-lab/config --ssh-host k3s
```

The first command takes a fresh snapshot (otherwise the last nightly one is
used). Put the seal key and `init.json` from Bitwarden in place for the rig
(`--seal-key`, `--init-json`) and delete them afterwards. The script uses the
same pinned image and `static` seal key, restores the snapshot
(`sys/storage/raft/snapshot-force`), checks auto-unseal after the restore and
after a restart, issues a rig root token from the recovery keys, compares every
ExternalSecret field with the live Secret by SHA-256, then revokes the token and
removes the rig. No values are printed. Exit 0 means the restore matched.

For a real restore by hand:

- `node_id = "openbao-0"` and the config from `values/openbao.yaml`; otherwise
  there is no leader after restore (`cannot find peer`).
- `/openbao/audit` must be writable, or post-unseal fails with
  `failed to setup audit table`.
- Initialise the empty node temporarily (`recovery_shares=1`) and run
  `snapshot-force` with its token; after the restore the old recovery keys (3 of
  5) and auto-unseal with the same seal key apply.
- OpenBao 2.7 disables unauthenticated generate-root by default. Without admin
  login, temporarily set `disable_unauthed_generate_root_endpoints = false` in
  the listener, issue root from the recovery keys, do the work, revoke the token
  and revert the setting.
- Outside the cluster `kubernetes` auth does not start (no SA CA); on a rig that
  is expected.
- The nightly snapshot RPO is up to 24 h: take a manual snapshot after changing
  secrets.

### Scheduler from SQLite

Source: the `backup.sh` directory (`local-data/local/backups/scheduler/<ts>`):

```bash
B=local-data/local/backups/scheduler/<ts>
(cd "$B" && shasum -a 256 -c SHA256SUMS)
sqlite3 -readonly "$B/scheduler-data/scheduler.db" 'pragma integrity_check'
```

Rig: a copy of `scheduler.db` in its own directory, the live image by digest,
the env from `manifests/scheduler.yaml`, its own temporary token file, a port on
`127.0.0.1` only. Do not run ha-bridge: without a consumer no events are
delivered. Compare `GetStatus`, `ListSchedules` and `ListTimers` of the rig and
live by `id`, `revision`, `nextDueUnix`, `payloadJson`. Then remove the
container and the database copy.

A live restore follows the scheduler README: scale 0, files into PVC
`scheduler-data`, scale 1, `GetStatus`. The rule must never get a second
executor live.
