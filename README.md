# Yandex Station Midi home lab

A Proxmox host runs a HAOS VM and an Ubuntu VM with K3s; a Yandex Station Midi
runs Pulsar firmware. Addresses in public docs are examples; real ones live in
`secrets/`.

## Where to start

- [Current state](docs/STATE.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Operations](docs/OPERATIONS.md)
- [Kubernetes/K3s](docs/KUBERNETES-OPERATIONS.md)
- [Network and ports](docs/NETWORK.md)
- [Rebuild](docs/REBUILD.md)
- [Secrets and access](docs/SECRETS.md)
- [All docs](docs/README.md)

## Layout

```text
projects/station/        Pulsar, BLE gateway, station tools
projects/home/           Proxmox, K3s, Terraform, VPN
projects/home-assistant/ HA, voice, MA, TTS, dashboards
projects/mobile/         Android client
solutions/               reusable services (scheduler, mcp-gateway, ...)
packages/                proto, contracts, shared Rust/Kotlin code
platform/                CI, Bazel, deploy, quality checks
docs/                    operations and policies
secrets/                 real addresses, access, recovery (outside Git)
```

## Components

- HAOS is the only HA runtime: Home Assistant, Music Assistant and Matter
  Server run as add-ons.
- K3s runs STT/TTS, voice-proxy, agent-host assistants, the scheduler and its
  executors, intercom, mcp-gateway, phone-push, secrets-gateway, currency-bot,
  OpenBao, Vaultwarden, Nexus and observability. Flux applies all of it except
  OpenBao.
- VPN: self-hosted WireGuard and ocserv in CT 102.
- Station: Pulsar (Rust, armhf), the on-device wake word «Рикардо», BLE gateway.
- Android: `dev.proflyder.home` in `projects/mobile/android`.
- CI/CD: PR, then `ci-ok`, then squash merge; `deploy-home` pins digests and
  Flux applies them. CI has no inbound access to K3s.

Versions, addresses and ports are in `docs/STATE.md` and `docs/NETWORK.md`;
access is in `docs/SECRETS.md` ("Host access").

## Tests

```bash
mise run test      # hermetic
mise run coverage  # reports/TEST-COVERAGE.md, not tracked
mise run test:e2e  # live HA/BLE, needs tokens
```

Layers, live checks and CI are described in `docs/TESTING.md`.

## Publishing

Changes reach `develop` only through a squash-merged PR with a green `ci-ok`.
The merge recomputes pins and Flux applies the services. The pre-push hook runs
`node platform/quality/audit_repository.mjs`, the private-data registry
(`docs/SECURITY.md`) and Gitleaks. Branch and PR flow: `docs/GIT.md`.

Secrets, voice recordings, backups and heavy builds stay outside Git.
