# Project observability

Dashboard JSON lives in `chart/dashboards/`; `chart/templates/dashboards.yaml`
packs each file into a ConfigMap with `grafana_dashboard: "1"` and the Home
Assistant folder. LAN UI: `http://192.0.2.27:30300/` (NodePort `grafana-lan`);
HTTPS: `https://grafana.home.example.com/` (LAN/VPN through Traefik).

Release `ha-observability` goes into namespace `monitoring`; the Grafana
sidecar reads ConfigMaps only from `monitoring` and provisions the JSON. Flux
reconciles the release together with Prometheus/Loki/Alloy: HelmRelease
`ha-observability` in `projects/home/kubernetes/observability/manifests/` takes
the chart from Git. Change dashboards by merging to `develop`; no manual
`helm upgrade`. UI edits of provisioned dashboards are not saved, so edit the
JSON. Datasource UIDs are `prometheus` and `loki`; dashboard UIDs are stable.

Five dashboards: the K3s VM (file `nettop.json`), cluster, runtime voice
endpoints, infrastructure logs and the currency bot. `currency-bot.json` shows
`currency_bot_rate` (USD/RUB to KZT, buy/sell), job runs and failures, parse
duration, Telegram send failures, HTTP requests by route and status, plus Loki
panels for log volume by `level` and ERROR lines of
`{namespace="currency-bot"}`. Its default range is `now-7d` to match Loki
retention.

Pinned Prometheus/Grafana, Loki and Alloy values:
`projects/home/kubernetes/observability/values/`. Retention: Prometheus
7d/12GB on a 20Gi PVC; Loki 7d on a 20Gi PVC with the Compactor on. That is
not a hard disk quota; watch free space.

Alloy collects CRI logs of `kube-system`, `monitoring`, `currency-bot` and
`openbao`, except its own pod. Redaction strips Bearer, `token=`, `password=`,
`api_key=` and Telegram bot tokens (`<digits>:<35 chars>`);
`projects/home-assistant/deploy/test_charts.py::AlloyPrivacy` checks the
contract. Speech text, assistant requests and answers and private HA data are
not collected. Adding a log source needs its own content review; the redaction
regex alone is not enough.

Alerts go to Telegram through `k8s/home-assistant/assistant-telegram`
(`token`, `owner_id`, the assistant's personal bot; a quote reply to an alert
goes to the personal agent-host). The Watchdog ping to heartbeat has a 10 s
webhook timeout, and the standard Alertmanager delivery alerts exclude
`integration="webhook"`; persistent ping failures fire `HeartbeatPingFailing`.

Applications need no native `/metrics`: the health exporter collects TCP
availability, and node-exporter, kubelet and kube-state-metrics cover host and
container state. The speaker measures STT, assistant and TTS latency
(`pulsar_assistant_stage_seconds`, `projects/station/pulsar/README.md`).
