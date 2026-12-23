# Lab documentation

Only current operational documents. History lives in Git. Secrets live only in
`secrets/` and OpenBao.

## Start

| Document | Contents |
|---|---|
| [`STATE.md`](STATE.md) | current facts: host, VMs, HA, K3s, VPN, OpenBao, CI/CD, station |
| [`OPERATIONS.md`](OPERATIONS.md) | daily commands and rollbacks |
| [`NETWORK.md`](NETWORK.md) | public LAN and port layout; real addresses in `secrets/NETWORK.md` |
| [`PENDING.md`](PENDING.md) | open work, P1 to P3 |
| [`AUDIT.md`](AUDIT.md) | open audit findings by module, with severity and order |

## Operations

| Document | Contents |
|---|---|
| [`KUBERNETES-OPERATIONS.md`](KUBERNETES-OPERATIONS.md) | K3s, Helm, Grafana, volumes |
| [`INSTALL-PROXMOX.md`](INSTALL-PROXMOX.md) | PVE, VMs, Terraform, Wi-Fi uplink |
| [`REBUILD.md`](REBUILD.md) | recovery after losing a host, VM or the station |
| [`TESTING.md`](TESTING.md) | hermetic and live checks, CI |
| [`GIT.md`](GIT.md) | branches, pull requests, protection, rollout |
| [`AGENT-SETUP.md`](AGENT-SETUP.md) | agent instructions: skills, hooks, rules, workers, how to extend them |
| [`WORKSTATION.md`](WORKSTATION.md) | one-command workstation: mise, OpenBao token, SSH |
| [`SECRETS.md`](SECRETS.md) | OpenBao path catalogue (names, no values) |

## Policy and design

| Document | Contents |
|---|---|
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | components and flows |
| [`DECISIONS.md`](DECISIONS.md) | decision records |
| [`SECURITY.md`](SECURITY.md) | network, VPN, secrets, updates, private-data registry |
| [`GRPC.md`](GRPC.md) | gRPC contract |
| [`MONOREPO.md`](MONOREPO.md) | repository structure |

## Station

| Document | Contents |
|---|---|
| [`STATION-SOFTWARE.md`](STATION-SOFTWARE.md) | speaker software, `station-audit`, OTA/ADB fortress, Wi-Fi provisioning |
| [`WAKE-WORD.md`](WAKE-WORD.md) | building and installing the wake word |

## Rules

1. Docs are in English and hold only what code cannot: why, where, contracts,
   runbooks, hardware facts, traps. No restating code.
2. Facts go to `STATE.md`, open work to `PENDING.md`, commands to
   `OPERATIONS.md`, decisions to `DECISIONS.md`.
3. No diaries, finished plans or one-off audits; open audit findings live in
   `AUDIT.md` and `audit/` until they are fixed. Link to the owner of a fact
   instead of copying it.
4. Public docs use example addresses `192.0.2.x`; real ones live in `secrets/`.
5. Before publishing: `mise run test` and the private-data check in
   `SECURITY.md`.
