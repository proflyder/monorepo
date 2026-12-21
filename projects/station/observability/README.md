# Speaker observability

Dashboards and alerts for the Midi running Pulsar. The daemon exports metrics at
`http://<speaker>:9101/metrics`; see the Prometheus section of
[`pulsar/README.md`](../pulsar/README.md).

## Dashboards

JSON lives in `chart/dashboards/`. `chart/templates/dashboards.yaml` wraps each
file in a ConfigMap labelled `grafana_dashboard: "1"` with the `grafana_folder`
annotation set from `values.yaml` (`Колонка`, the Russian folder name shown in
Grafana). The Grafana sidecar of release `monitoring` reads ConfigMaps in
namespace `monitoring` and creates a separate folder, apart from Home Assistant.

| File | UID | Content |
|---|---|---|
| `station-hardware.json` | `station-hardware` | CPU, load, SoC temperature, RAM, disk, uptime |
| `station-pulsar.json` | `station-pulsar` | assistant, audio and calls, HA link, wake word |

Datasource UID is `prometheus`. Dashboards are provisioned, so UI edits are not
saved: change the JSON in Git. Flux installs release `station-observability`
from `develop` via
`projects/home/kubernetes/observability/manifests/helmrelease-station-dashboards.yaml`.

## Scrape and alerts

- Job `station` in `projects/home/kubernetes/observability/values/prometheus.yaml`,
  target `${STATION_IP}:9101` from `Secret/flux-app-settings`.
- PrometheusRule `home-station-alerts` in
  `projects/home/kubernetes/observability/rules/prometheusrule-station.yaml`,
  Telegram, severity `warning`:
  - `StationDown`: no `up{job="station"}` for 5 minutes;
  - `StationCpuHot`: SoC above 85 °C for 10 minutes;
  - `StationMemoryHigh`: available below 10% of RAM for 10 minutes;
  - `StationDiskFilling`: less than 15% of `/data` free, or projected to fill
    within 24 h, for 30 minutes.
- Prometheus in `monitoring` has no egress NetworkPolicy, so the external
  target needs no extra rule.

`projects/home/kubernetes/observability/test_prometheusrule.py` checks that
every metric used by the rules and these dashboards exists in
`pulsar/satellite/crates/pulsar-metrics/src/catalog.rs`
(`python3 -m unittest projects.home.kubernetes.observability.test_prometheusrule`).
