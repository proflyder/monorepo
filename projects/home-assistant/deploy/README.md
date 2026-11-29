# Kubernetes runtime Home Assistant

Chart `chart/` (релиз `runtime`, Flux `app-voice-runtime`) управляет Piper,
Whisper, GigaAM, голосовым прокси `voice-proxy` и TCP health exporter. HA Core,
**Music Assistant** и **Matter Server** работают отдельно в HAOS как add-ons.
Все Deployment используют hostNetwork (loopback и LAN discovery) и Recreate;
данные — в Retain local PV/PVC.

Ассистенты — agent-host: личный `agent-host-personal` и рабочий
`agent-host-work`, деплой —
[`projects/home/kubernetes/agent-host`](../../home/kubernetes/agent-host/README.md).
Голос колонки идёт через voice-proxy в экземпляр по профилю колонки.

HAOS обращается к HA напрямую `.28:8123` (`internal_url`); voice-proxy
слушает `.27:8643` и ограничен nftables-правилом: только HAOS `.28` и сам K3s
`.27` (`projects/home/kubernetes/voice-firewall`).

## Что откуда

| Workload | Где описан | Образ |
|---|---|---|
| `gigaam`, `whisper`, `piper`, `runtime-health-exporter` | приватные values (`workloads`), chart рендерит только имена из `privateWorkloads` | приватные values; exporter — pin `HEALTH_EXPORTER_IMAGE` через postRenderer |
| `voice-proxy` | `chart/templates/voice-proxy.yaml`, включается values HelmRelease | pin `VOICE_PROXY_IMAGE` |
| smoke hook | `chart/templates/smoke-hook.yaml` | pin `HOME_DEPLOY_IMAGE` |

Приватные values — OpenBao `secret/k8s/flux-system/runtime-values` (поле
`values`, без токенов): узел, storage и workloads STT/TTS/exporter. ESO создаёт
`Secret/runtime-values` для `valuesFrom`. Workload из приватных values, которого
нет в `privateWorkloads`, chart не рендерит. Не добавлять реальные private
values в Git и не выводить `helm get values` в публичные отчёты.

## voice-proxy

Rust-сервис [`solutions/voice-proxy`](../../../solutions/voice-proxy/README.md),
образ `//solutions/voice-proxy:voice-proxy_image` (distroless, без shell),
пушится байт-в-байт `//solutions/voice-proxy:voice-proxy_push`.

| Что | Откуда |
|---|---|
| Адрес HA | `voiceProxy.haUrl` = `http://${HAOS_IP}:8123` (`flux-app-settings`) |
| Токен HA | `Secret/ha-service-token#token` (ESO `k8s/home-assistant/ha-service-token`) |
| Токен голосового API mcp-gateway | `Secret/mcp-gateway-voice#token` |
| Токен scheduler | `Secret/scheduler-auth#service_token` |
| Таблица профиль → экземпляр | ConfigMap `assistant-routes` из `flux/assistant-routes.yaml` |
| Ключи экземпляров | `Secret/assistant-keys` (`work`, `personal`) |

Токены монтируются файлами (`*_TOKEN_FILE`) и перечитываются при каждом
использовании, поэтому ротация не требует рестарта. Probe — только TCP
`:8643`: exec-probe в distroless не работает. Под занимает host-порт 8643 и
становится готов только после того, как прежний владелец порта завершился.

Профиль `personal` и запросы без профиля (`GET /v1/models`, health) идут в
`agent-host-personal`, `work` — в `agent-host-work`; голос попадает в
закреплённую сессию «Колонка» экземпляра.

## Images и CI

Юнит `voice-runtime` (`platform/ci/units.mjs`) собирает Bazel-образы
`voice-proxy`, `health-exporter` и `home-deploy` (карта
`deploy.bazel_images`). `deploy-home` только пинует проверенные digest'ы; Flux
(`HelmRelease/runtime`) обновляет релиз, post-upgrade hook проверяет Assist
через `conversation.assistant` (`home-deploy assist-smoke`) и при провале
откатывает релиз на прежнюю ревизию. Сборка без новых digest'ов не перезапускает
контур.

Health exporter — Rust-бинарник `health-exporter/crates/health-exporter`
(`//projects/home-assistant/deploy/health-exporter:health-exporter_image`):
метрики `up` по endpoint'ам, порт 9116, цели из переменных `ENDPOINT_HOST_*`.
PostRenderer задаёт ему image, command и пустые `volumeMounts`/`volumes`,
поэтому приватные values менять не нужно.

## Storage

`apply-runtime.sh` применяет storage (PV/PVC) через `kubectl`, workloads — Flux.
Для ручного полного apply нужен digest exporter'а
`HEALTH_EXPORTER_IMAGE=ghcr.io/proflyder/health-exporter@sha256:…`. PV/PVC
помечены `helm.sh/resource-policy: keep` и не входят в Helm-релиз.

Том выведенного прежнего личного ассистента остаётся в storage приватных
values и на узле; где он лежит и как забэкаплен — `docs/DECISIONS.md`,
решение 75.

## Проверки

```bash
python3 -m unittest discover -s projects/home-assistant/deploy -p 'test_*.py' -v
bazel test //platform/deploy-rs/...
cargo test -p health-exporter
cargo test -p voice-proxy
helm lint projects/home-assistant/deploy/chart
helm lint projects/home-assistant/observability/chart
```

Health exporter проверяет только TCP connect и экспортирует
`home_endpoint_up{endpoint="..."}`; это не измерение end-to-end voice latency.
Полные live проверки — `e2e/kubernetes_runtime.py`, `e2e/wyoming_smoke.py`
и HA E2E в `../e2e/`. [Эксплуатация](../../../docs/KUBERNETES-OPERATIONS.md).
