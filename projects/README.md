# projects

Compositions of solutions. Project-specific configs, env, manifests, systemd
and deployment live here, but **no** business logic.

```text
projects/station/          Pulsar, BLE gateway, station configs and tools
projects/home-assistant/   HA, voice, STT/TTS, HA observability
projects/home/             Proxmox, K3s/Flux manifests, VPN, backups, Windows PC
projects/mobile/           Android client
```

The same `solutions/scheduler`/`ha-bridge` runs with different databases,
ports and endpoints; a project only sets the composition.

## Rules

- a project knows which solutions and which of their instances it uses;
- a solution knows nothing about projects;
- secrets and endpoints live only in project env/config;
- other projects never import a project's deploy files.
