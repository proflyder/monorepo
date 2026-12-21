# Proxmox, HAOS, K3s: install and reinstall

Current facts: `STATE.md`. Real IPs and MACs:
`local-data/proxmox-install/install-settings.md`. The private Wi-Fi profile and
recovery data live in `secrets/`.

## Before a reinstall

- SATA SSD `/dev/sda1` ext4 `pve-backup` is mounted at `/mnt/pve/backup` (fstab
  by UUID, `nofail`) as PVE storage `backup` (dir, content backup,
  `is_mountpoint`) with the `nightly` job (vzdump 100,101,102,103 at 04:00). A
  PVE reinstall does not touch this disk: pick only `nvme0n1` in the installer.
- VMs use UEFI, the guest agent, startup order 1/2.
- Terraform: `projects/home/proxmox/terraform/`; state is root-only on PVE.
- Wi-Fi uplink: `projects/home/proxmox/wifi-uplink/`, with Ethernet fallback.

## Reinstalling PVE

The installer wipes the whole NVMe. Check the backup and the private IP/MAC
notes first. Use Ethernet and a local console during the install.

1. Write the local ISO `local-data/proxmox-install/proxmox-ve_9.2-1.iso`.
2. Boot UEFI, Install Proxmox VE, disk `nvme0n1`.
3. ext4: `maxroot=64`, `swapsize=8`, `minfree=16`; the rest is LVM-thin.
4. Country, timezone and keyboard from the private notes.
5. Network: Ethernet plus static IP, gateway and DNS from the private notes; the
   installer creates `vmbr0`.
6. After reboot open `https://<PVE_IP>:8006` (self-signed TLS).
7. Add a dedicated SSH key through `install-settings.md`/wrapper; compare the
   host key fingerprint with the console.
8. Check PVE version, storage, bridge, time, updates.

## Terraform and VMs

Check the private tfvars before `terraform apply`: VM ID, memory, disk, static
CIDR, gateway, MAC. Do not reuse an old config-drive instance ID without
checking SSH host keys and the network.

After apply:

- HAOS: restore a supported backup through Supervisor; check `internal_url`,
  trusted proxy, the MA/Matter add-ons.
- K3s VM: restore data/PVs and bootstrap Flux per `KUBERNETES-OPERATIONS.md`.
- Check `.28:8123`, `.27:30300/`, HTTPS ingress, voice and music.

## Wi-Fi uplink

- Wi-Fi stays on PVE; `home-uplink` attaches either Ethernet or Wi-Fi
  4addr/WDS to `vmbr0`. VM IPs and URLs do not change.
- Never attach both uplinks to the bridge at once.
- After changing the AP or driver repeat the canary: separate MAC, DHCP,
  gateway, IPv6 multicast. A plain ping of PVE does not prove L2 for the VMs.
- The wpa_supplicant profile is 0600 and outside Git; installer:
  `projects/home/proxmox/wifi-uplink/install.py`.

## Acceptance

```bash
pveversion
ip -br addr
bridge link
curl -fsS -o /dev/null -w '%{http_code}\n' http://192.0.2.28:8123/
curl -fsS -o /dev/null -w '%{http_code}\n' http://192.0.2.28:8095/
curl -fsS -o /dev/null -w '%{http_code}\n' http://192.0.2.27:30300/api/health
ssh -F ~/.ssh/home-lab/config k3s 'sudo -n k3s kubectl get pods -A'
```

After a reboot check VM autostart, HA, K3s, Sendspin, Spotify, Pulsar and HTTPS
ingress. A full disaster restore and a power-loss test are separate
acceptances.
