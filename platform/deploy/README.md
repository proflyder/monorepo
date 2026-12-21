# platform/deploy

Shared deployment templates and `resolve.sh`. The `home-deploy` CLI itself is
the Rust crate [`platform/deploy-rs`](../deploy-rs/README.md).

- `resolve.sh` finds and runs the Rust binary from deploy scripts. Unit scripts
  source it and call `home_deploy`.
- `kubernetes/` holds shared cluster-scoped manifests (storage classes).

Binary lookup order: `$HOME_DEPLOY`, then `home-deploy` in `PATH`, then
`bazel-bin/platform/deploy-rs/home-deploy` after `bazel build`, then
`bazel run //platform/deploy-rs:home-deploy --`. `DEPLOY_NO_BUILD=1` forbids
the two Bazel fallbacks. The node that runs `nft/apply.sh` needs an installed
binary or `HOME_DEPLOY`.

CI does not run this tool to deploy; Flux applies (decision 54). Admin scripts
and in-cluster Jobs call it. The image `ghcr.io/proflyder/home-deploy`
(`//projects/home/kubernetes/scheduler:home-deploy_image`) is the same binary
on distroless; the preflight Job and the Assist smoke Job of the `runtime`
release (unit `voice-runtime`) run it.

## Command invariants

`home-deploy --help` lists the commands. What the help does not say:

- `render` fails on an unknown or empty placeholder and on any leftover `${`,
  so a half-rendered manifest never reaches the cluster.
- `render --rollout-key K` puts the first 12 hex of the sha256 of the whole
  rendered unit (with `BUILD_ID` and K masked) into the pod template.
  `BUILD_ID` is only a Deployment annotation, so a new Git revision with
  unchanged content does not restart pods (decision 38). `build-id` is for
  tracing only, never for the pod template.
- `converge`: Service/PVC use `apply`. A missing Deployment is created; an
  existing one is replaced with `replace` at its `resourceVersion`, which
  removes drift (except with `--preserve-replicas`/`--preserve-env`).
  `--summary-file` writes `created|unchanged|rolled-out` from
  `metadata.generation`.
- `state rollback` skips a Deployment without `.applied` and restores the
  recorded object whole.
- `preflight` is read-only: retired HA writers are off, no alarm is ringing,
  the scheduler reports `ready=true`, and the HA endpoint points to it.

## Deployment rules

- Services listen on loopback or LAN and are never published to the internet.
- External access goes only through the self-hosted VPN (ocserv).
- Secrets come through env or secret files.
- `ha-bridge` talks to HA; it does not control Pulsar directly.
