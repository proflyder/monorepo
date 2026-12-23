# INF1. Kubernetes and home infrastructure

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Scope: `projects/home/**` except `projects/home/kubernetes/scheduler`, at `ec2d00fc`.

## INF1-08. Changes to assistant prompts do not reach the running assistant

- P2, bug, size M
- Where: `K/agent-host/personal/kustomization.yaml:13-26`, `K/agent-host/work/kustomization.yaml:12-19`, `K/agent-host/chart/templates/deployment.yaml:22-27`, `solutions/agent-host/crates/agent-host/src/reload.rs:161-170`, `solutions/agent-host/crates/agent-host/src/cli_stream/mod.rs:58`
- Problem: The persona, context and channel prompts are read once at start. `ConfigReload` compares only `agent.yaml`. The ConfigMap name has no hash and the pod template has no checksum, so a merge that changes only a prompt file is reported as deployed while the old text stays in use until an unrelated restart.
- Fix: include the prompt and skill files in the revision that `ConfigReload` compares and restart when idle. M
- Left open: the fix belongs in `reload.rs` of `solutions/agent-host`, which another change is editing.

## INF1-10. Every merge to develop upgrades both agent-host releases and runs a model turn

- P2, design, size M
- Where: `K/agent-host/flux/base/helmrelease.yaml:15`, `:27-35`, `K/agent-host/chart/templates/smoke-hook.yaml`
- Problem: `reconcileStrategy: Revision` on the monorepo GitRepository makes a new chart version for every commit, including changes unrelated to agent-host. Each one is a Helm upgrade for both instances with a post-upgrade smoke that asks for a chat completion. An unrelated merge can therefore end in a rollback when the smoke fails.
- Evidence: plausible: follows from the manifests and Flux's documented behaviour of `Revision`. The Helm history was not checked.
- Fix: use `ChartVersion` and raise the chart version when the chart changes, or give the chart its own source with an ignore list. M
- Left open: it needs a choice. `ChartVersion` means someone or CI must raise the version with every chart change; a separate source with an ignore list does not.
