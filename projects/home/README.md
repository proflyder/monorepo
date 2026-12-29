# projects/home

The home deployment. It composes two independent projects (`projects/station`
for Pulsar, ADB and BLE; `projects/home-assistant` for HA, MA, STT and TTS) with
the home solutions (`solutions/scheduler`, `solutions/ha-bridge`,
`solutions/intercom`, `solutions/mcp-gateway` and others). The station and HA
update independently, and project-specific configuration stays out of
`solutions/`. Architecture: `docs/ARCHITECTURE.md`.

| Path | Contents |
|---|---|
| [kubernetes/](kubernetes/README.md) | K3s: Flux, OpenBao, ingress, application units |
| [proxmox/](proxmox/README.md) | Proxmox host, VMs and CTs, VPN, bb server, Wi-Fi uplink |
| [backup/offsite/](backup/offsite/README.md) | offsite backup (restic to Google Drive) |
| [backup/t3/](backup/t3/README.md) | copies of T3 Code threads from the owner's Mac |
| `backup/pve/` | vzdump freshness metrics on the Proxmox host, only for guests in an enabled backup job (`install.sh` runs from the Mac) |
| [cloudflare/heartbeat/](cloudflare/heartbeat/README.md) | external dead man's switch for Alertmanager |
| [windows-pc/](windows-pc/README.md) | Windows desktop "komp": WoL, OpenSSH forced command |
| `e2e/` | local scheduler + ha-bridge E2E |

`e2e/run-scheduler-smoke.sh` builds the real scheduler and ha-bridge into a
temp directory and runs them against a fake HA on loopback. It never touches
live HA, ADB or deployment config (`*_TOKEN_FILE`, DB paths, queues).
