# Proxmox bootstrap

The Proxmox host and its guests: VM 100 `haos`, VM 101 K3s, CT 102 `vpn`,
CT 103 `bb`; CT 104 `node` is prepared but not created. Facts (versions, addresses, resources): `docs/STATE.md`; real
addresses: `secrets/NETWORK.md`; physical install and recovery:
`docs/INSTALL-PROXMOX.md` and `docs/REBUILD.md`.

| Path | Contents |
|---|---|
| [vpn/](vpn/README.md) | CT 102: ocserv and WireGuard |
| [bb/](bb/README.md) | CT 103: bb server |
| [node/](node/README.md) | CT 104: agent node (not created yet) |
| [wifi-uplink/](wifi-uplink/README.md) | Wi-Fi 4-address/WDS uplink for `vmbr0` with Ethernet fallback |
| `terraform/` | VMs 100 and 101 (`prevent_destroy`) |
| `cloud-init.yaml` | public part of the K3s cloud-init (the private part adds the SSH key); keeps SSH host keys when the instance ID changes |
| `authorize.sh HOST KEY KNOWN_HOSTS` | run interactively from the Mac after installing PVE: ssh-copy-id of a dedicated key; check the fingerprint on the physical console |
| `bootstrap-host.sh` | no-subscription repository, disables enterprise/Ceph feeds, simulates the upgrade (the upgrade and reboot are separate steps) |
| `set-startup-order.sh` | startup order 1/2/3 for HAOS, K3s, bb (runs as root: the PVE API needs `Sys.Modify`, which the API user lacks) |
| `versions.sh` | CT template and Node.js versions |

## Terraform

- Config and state live on PVE in root-only `/var/lib/home-terraform/`. After
  an apply the state goes to OpenBao
  `secret/infra/proxmox/terraform#pve_terraform_tfstate`. Config is synced
  from the tracked `main.tf`; the lock file is copied back.
- Run it on Linux with CA verification (Go TLS on macOS ignores
  `SSL_CERT_FILE`), `insecure=false`, CA fetched over verified SSH. Endpoint
  and token come from the environment, not tfvars.
- The API user has read-only audit, VM admin only on 100/101, space on `local`
  and `local-lvm`, and `vmbr0`. Terraform ignores the startup policy.
- The K3s static IP comes from the private variables `k3s_ipv4_address` (CIDR)
  and `k3s_ipv4_gateway`; the DHCP default is only for new installs.
- State uses a local file lock: never run two applies at once.

## Checks

```bash
python3 -m unittest discover -s projects/home/proxmox -v
bash -n projects/home/proxmox/authorize.sh
```
