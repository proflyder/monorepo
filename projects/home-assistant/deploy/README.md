# Home Assistant Kubernetes runtime

Chart `chart/` (release `runtime`, Flux `app-voice-runtime`) runs Piper,
Whisper, GigaAM, the voice proxy `voice-proxy` and the TCP health exporter. HA
Core, **Music Assistant** and **Matter Server** run separately in HAOS as
add-ons. Every Deployment uses hostNetwork (loopback and LAN discovery) and
Recreate; data sits on Retain local PV/PVCs.

The assistants are agent-host instances, `agent-host-personal` and
`agent-host-work`, deployed from
[`projects/home/kubernetes/agent-host`](../../home/kubernetes/agent-host/README.md).
The speaker voice goes through voice-proxy to the instance chosen by the
speaker profile.

HAOS reaches HA directly at `.28:8123` (`internal_url`). voice-proxy listens on
`.27:8643`, and an nftables rule allows only HAOS `.28` and the K3s node `.27`
(`projects/home/kubernetes/voice-firewall`).

## Sources

| Workload | Defined in | Image |
|---|---|---|
| `gigaam`, `whisper`, `piper`, `runtime-health-exporter` | private values (`workloads`); the chart renders only names listed in `privateWorkloads` | private values; the exporter uses pin `HEALTH_EXPORTER_IMAGE` through a postRenderer |
| `voice-proxy` | `chart/templates/voice-proxy.yaml`, enabled by HelmRelease values | pin `VOICE_PROXY_IMAGE` |
| smoke hook | `chart/templates/smoke-hook.yaml` | pin `HOME_DEPLOY_IMAGE` |

Private values live in OpenBao `secret/k8s/flux-system/runtime-values` (field
`values`, no tokens): node, storage and the STT/TTS/exporter workloads. ESO
creates `Secret/runtime-values` for `valuesFrom`. A workload in the private
values that is missing from `privateWorkloads` is not rendered. Never put real
private values in Git or paste `helm get values` into public reports.

## voice-proxy

Rust service [`solutions/voice-proxy`](../../../solutions/voice-proxy/README.md),
image `//solutions/voice-proxy:voice-proxy_image` (distroless, no shell),
pushed byte for byte by `//solutions/voice-proxy:voice-proxy_push`.

| What | Source |
|---|---|
| HA address | `voiceProxy.haUrl` = `http://${HAOS_IP}:8123` (`flux-app-settings`) |
| HA token | `Secret/ha-service-token#token` (ESO `k8s/home-assistant/ha-service-token`) |
| mcp-gateway voice API token | `Secret/mcp-gateway-voice#token` |
| Entity ids of the speaker and the voice profile | `voiceProxy.entities` in `chart/values.yaml` |
| Scheduler token | `Secret/scheduler-auth#service_token` |
| Profile to instance table | ConfigMap `assistant-routes` from `flux/assistant-routes.yaml` |
| Command repair table | `chart/files/voice-repair.yaml`, ConfigMap `voice-repair`; a change restarts the pod |
| Instance keys | `Secret/assistant-keys` (`work`, `personal`) |

Tokens are mounted as files (`*_TOKEN_FILE`) and reread on every use, so
rotation needs no restart. The probe is TCP `:8643` only: exec probes do not
work in distroless. The pod holds host port 8643 and becomes ready only after
the previous holder of the port is gone.

Profile `personal` and requests without a profile (`GET /v1/models`, health)
go to `agent-host-personal`; `work` goes to `agent-host-work`. Voice lands in
the instance's pinned session «Колонка» ("Speaker").

### Which repaired commands may act

[Command repair](../../../solutions/voice-proxy/README.md#command-repair) runs
commands that speech recognition got slightly wrong. The wake word, the
vocabulary and the permissions are in `chart/files/voice-repair.yaml`. Change
`solutions/voice-proxy/testdata/repair/table.yaml` together with it; a test
compares them. A new intent must be listed there or in `NEVER_REPAIRED` of
`test_voice_routing_contract.py`.

- PC power off (`KompOff`) and unlock (`KompUnlock`): only when every word of
  the command was recognised and just a wake word leftover was cut. A guessed
  word could cost unsaved work or open a session with private data.
- Opening the station setup window (`StationGatewayOn`): the same rule, because
  it opens a way to change the Wi-Fi settings.
- Alarm stop: any repair. It is one short word right after the wake word, and a
  miss leaves the alarm ringing while the assistant thinks.
- Alarms, timers, notes and music by name are never repaired. They contain free
  text and match almost anything, and time commands go to the assistant anyway.

## Images and CI

Unit `voice-runtime` (`platform/ci/units.mjs`) builds the Bazel images
`voice-proxy` and `health-exporter` (map `deploy.bazel_images`); the hook's
`home-deploy` image comes from unit `scheduler`. `deploy-home` only pins verified digests. Flux
(`HelmRelease/runtime`) upgrades the release; a post-upgrade hook checks
Assist through `conversation.assistant` (`home-deploy assist-smoke`) and rolls
back to the previous revision on failure. A build with no new digests does not
restart anything.

The health exporter is the Rust binary `health-exporter/crates/health-exporter`
(`//projects/home-assistant/deploy/health-exporter:health-exporter_image`):
`up` metrics per endpoint on port 9116, targets from `ENDPOINT_HOST_*`
variables. The postRenderer sets its image, command and empty
`volumeMounts`/`volumes`, so the private values need no change. It only checks
TCP connect and exports `home_endpoint_up{endpoint="..."}`; this is not an
end-to-end voice latency measurement.

## Storage

`projects/home/kubernetes/apply-runtime.sh` applies storage (PV/PVC) with
`kubectl`; Flux applies the workloads. A manual full apply needs the exporter
digest `HEALTH_EXPORTER_IMAGE=ghcr.io/proflyder/health-exporter@sha256:…`.
PV/PVC carry `helm.sh/resource-policy: keep` and are not in the Helm release.

## Checks

```bash
python3 -m unittest discover -s projects/home-assistant/deploy -p 'test_*.py' -v
bazel test //platform/deploy-rs/...
cargo test -p health-exporter
cargo test -p voice-proxy
helm lint projects/home-assistant/deploy/chart
helm lint projects/home-assistant/observability/chart
```

Full live checks: `e2e/kubernetes_runtime.py`, `e2e/wyoming_smoke.py` and the
HA E2E in `../e2e/`. Operations:
[`docs/KUBERNETES-OPERATIONS.md`](../../../docs/KUBERNETES-OPERATIONS.md).
