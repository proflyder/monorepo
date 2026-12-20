# OPERATIONS — ежедневные команды

Факты — `STATE.md`; K3s — `KUBERNETES-OPERATIONS.md`; сеть — `NETWORK.md`;
секреты и доступы — `SECRETS.md`, `WORKSTATION.md`. Подробные команды
модуля — в его README (таблица ниже); здесь только общие точки входа и то,
чего нет в README.

## Единая точка входа: `mise tasks`

`mise tasks` перечисляет локальные задачи. Деплоимые юниты и процедура отката
живут в `platform/ci/units.mjs` (`deploy` и `rollback`), список —
`mise run units`.

```bash
# принудительно подтянуть последние версии образов: gh workflow run deploy-now.yml
# (-f unit=…) или curl -fsS -X POST "$FLUX_RECEIVER_URL" (см. flux/README.md)
mise run deploy scheduler --dry-run
mise run deploy scheduler,ha-bridge --yes --watch
mise run deploy all --yes

mise run deploy:status scheduler          # последние запуски deploy-home
mise run deploy:status scheduler --live   # + read-only kubectl get deploy

mise run rollback scheduler --dry-run     # план из units.mjs
mise run rollback scheduler --yes         # выполнить документированную команду
```

`with-kube-tunnel.sh` отказывается работать без явного `KUBECONFIG` и
проверяет, что его сервер — `https://127.0.0.1:16443`; поэтому голый
`kubectl` и `~/.kube/config` не используются. `--live` и `rollback --yes` берут admin kubeconfig из OpenBao через fnox
(профиль `kube`) и сами поднимают туннель к API. `rollback` для `forward-only`
завершается ненулевым кодом, для `pulsar` только печатает команду для
станции.

Бэкапы — реестр `platform/ops/backups.mjs` (раздел «Backup»):

```bash
mise run backup:list
mise run backup:status [<id>] [--dry-run]
mise run backup:now <id> --dry-run|--yes
mise run backup:verify [<id>] --dry-run|--yes
```

`backup:now` выполняет только документированную команду цели; цель только
через UI (HA backup) печатает `manual`. Restore не автоматизирован: вывод
содержит `restore_doc`.

App-токены (модули доступа) и service-token:

```bash
mise run admin:scheduler-backup     # консистентная копия БД scheduler
mise run admin:service-token-init   # идемпотентно создаёт service_token, service_token_previous, app_tokens
mise run admin:app-token-bootstrap  # owner-токен (файл 0600, путь печатается, сам токен нет)
mise run admin:app-token-bootstrap -- --rotate-service   # ротация service-token
```

Bootstrap повторяем. Owner-токен выпускается один раз; повторный запуск
сверяет файл с seed и ничего не меняет, потерянный файл — только явный
`--rotate-owner`. Новый токен пишется во временный 0600-файл, который
переименовывается в целевой только после успешной CAS-записи в OpenBao.
Дальше: force-sync ExternalSecret с ожиданием **нового** `refreshTime` и
фактических значений в Secret, рестарт scheduler, проверка Secret и
`-service-token-sha256` в поде scheduler, owner-хэша в `app_tokens`. Без
`--rotate-service` сервисы не перезапускаются: service-token не меняется.
С `--rotate-service` старый токен уходит в `service_token_previous`,
синхронизируются `scheduler-auth`, `phone-push`, `mcp-gateway-scheduler`,
`intercom`, перезапускаются существующие deployment `phone-push`,
`mcp-gateway`, `intercom`, `ha-control`, `ha-bridge`, `ha-scenario`
(отсутствующие пропускаются с сообщением; voice-proxy перечитывает файл токена
сам и рестарта не требует),
затем `service_token_previous` становится `""`, синк и рестарт scheduler.
Прерванная ротация (previous не пуст) при следующем запуске доводится до
конца без второй ротации.

Preflight (до любых изменений) требует, чтобы `deployment/voice-proxy`
монтировал `scheduler-auth#service_token` (volume `scheduler`), и ищет legacy-значение в Secrets/ConfigMaps
`home-assistant` кроме производных ESO-секретов. Обход — `--skip-preflight`.

Потребители legacy app-токена «Мама», которые не меняются: HA
`secrets.yaml` → `scheduler_bearer` (`rest_command.scheduler_rpc`, только
app-RPC), старые APK, `secrets/home/scheduler.token` и `fnox`-профиль
`ingress`, seed сценариев и ручные e2e. `ha-control -healthcheck` ходит в
`/v1/catalog` legacy-токеном (`CONTROL_TOKEN`).

Скрипты с секретами — только `mise run admin:*` (`mise tasks | grep admin:`),
kubectl/helm — `mise run kubectl|helm -- …`. Разовая команда с kubeconfig:

```bash
mise run secrets:exec -- -P kube exec -- \
  platform/workstation/with-kube-tunnel.sh kubectl get pods -A
```

## secrets-gateway (owner-only секреты приложения)

Порядок первого включения (владелец; секреты и коды не печатать):

```bash
# 1. policy + auth/kubernetes/role/secrets-gateway (audience secrets-gateway)
mise run admin:openbao-bootstrap

# 2. merge; Flux выкатывает новый под. Если merge раньше шага 1 — под Pending,
#    Kustomization app-secrets-gateway NotReady, другие приложения не ломаются
# 3. force-sync ESO, дождаться пода и проверить Secret
mise run kubectl -- -n home-assistant annotate externalsecret secrets-gateway \
  force-sync="$(date +%s)" --overwrite
mise run kubectl -- -n home-assistant wait --for=condition=Ready \
  externalsecret/secrets-gateway --timeout=120s
mise run kubectl -- -n home-assistant get secret secrets-gateway \
  -o go-template='{{range $k, $v := .data}}{{$k}}{{"\n"}}{{end}}'

# 4. установить APK из CI (android-distribute) уже поверх нового сервера:
#    /v1/device/* существует только после шага 2, поэтому раньше привязка
#    невозможна. Старый APK после merge не умеет step-up.

# 5. привязать телефон: одноразовый код в файл 0600, действует 15 минут
mise run admin:secrets-device-enroll
# приложение: Система → Секреты → карточка «Привязать» над списком
# после привязки управление телефоном — в меню экрана «Устройство»
# проверить reveal/update, затем удалить файл с кодом
# повторная привязка — новый код; отзыв без телефона:
mise run admin:secrets-device-enroll -- --revoke

# 6. убрать legacy-файл последнего TOTP-шага (не используется):
mise run kubectl -- -n home-assistant exec deploy/secrets-gateway -- \
  rm -f /state/last-totp-step
```

Только после успешной привязки и проверки reveal/update удалить legacy-путь
`secret/k8s/home-assistant/secrets-gateway` (TOTP больше не нужен).

В Secret должен быть только `service_token`; в поде — SA `secrets-gateway` с
projected audience `secrets-gateway` (`automountServiceAccountToken: false`),
без root/operator token. PVC `secrets-gateway-state` хранит только
использованные step-up nonce (60 секунд). Код привязки — в
`secrets/local/secrets-gateway/device-enroll.txt` (0600), после проверки файл
удалить. `--revoke` удаляет ключ из OpenBao; сервис читает его на каждый
запрос, поэтому отзыв действует без рестарта (новые step-up и уже открытые
сессии перестают проходить). Маршрут `secrets.<HOME_DOMAIN>` — Traefik и
wildcard TLS, DNS-запись создаётся один раз вручную. Проверка и откат —
`projects/home/kubernetes/secrets-gateway/README.md`; API и step-up —
`solutions/secrets-gateway/README.md`.

## Ассистенты agent-host

Экземпляры `work` и `personal`; обе задачи ходят в кластер через
`mise run kubectl`.

```bash
mise run assistant:login personal   # перелогин CLI экземпляра (или /login в Telegram)
mise run assistant:cli work         # интерактивный CLI в поде, окружение как у ходов
```

Подробно — `projects/home/kubernetes/agent-host/README.md`.

## Где команды модулей

| Тема | Документ |
|---|---|
| VPN (ocserv, клиентские сертификаты, WireGuard, проброс портов) | `projects/home/proxmox/vpn/README.md` |
| BB server (CT 103), плагины, backup базы | `projects/home/proxmox/bb/README.md` |
| OpenBao | `projects/home/kubernetes/openbao/README.md` |
| External Secrets Operator | `projects/home/kubernetes/external-secrets/README.md` |
| Flux, pins, первая установка | `projects/home/kubernetes/flux/README.md` |
| HTTPS ingress, Cloudflare DNS | `projects/home/kubernetes/ingress/README.md` |
| Vaultwarden | `projects/home/kubernetes/vaultwarden/README.md` |
| ha-config-sync (доставка ha-voice) | `projects/home/kubernetes/ha-config-sync/README.md` |
| MCP-шлюз, голосовой маршрут, мост bb | `projects/home/kubernetes/mcp-gateway/README.md` |
| Планировщик, ha-bridge, ha-scenario, сид сценариев | `projects/home/kubernetes/scheduler/README.md` |
| Intercom | `projects/home/kubernetes/intercom/README.md` |
| secrets-gateway (OpenBao KV, device-key step-up, audit) | `solutions/secrets-gateway/README.md`, `projects/home/kubernetes/secrets-gateway/README.md` |
| wakegrant | `projects/home/kubernetes/wakegrant/README.md` |
| Currency bot | `projects/home/kubernetes/currency-bot/README.md` |
| Голосовой runtime (STT/TTS, voice-proxy) | `projects/home-assistant/deploy/README.md`, `KUBERNETES-OPERATIONS.md` |
| Ассистенты agent-host | `projects/home/kubernetes/agent-host/README.md` |
| Голос, фразы, профиль | `projects/home-assistant/ha-voice/README.md` |
| Комп (Windows-ПК) | `projects/home/windows-pc/README.md` |
| Модуль входа (logon provider) | `solutions/windows-logon-provider/README.md` |
| Android, App Distribution, ручной релиз | `projects/mobile/android/README.md` |
| BLE gateway | `projects/station/ble-gateway/README.md` |
| Wake-события и модель | `projects/station/tools/wakeword-personalize/README.md`, `WAKE-WORD.md` |
| Offsite backup | `projects/home/backup/offsite/README.md` |
| Тесты | `TESTING.md` |

## Доступ

```bash
adb connect 192.0.2.13:5555
ssh -i ~/.ssh/home-lab/station_ed25519 root@192.0.2.13   # пароль — fallback
mise run station:audit -- --ip 192.0.2.13                # read-only сверка

ssh -F ~/.ssh/home-lab/config pve|k3s|haos               # после secrets:pull
```

HA `http://192.0.2.28:8123`, MA `:8095`, Grafana LAN
`http://192.0.2.27:30300/`. HTTPS (LAN/VPN):
`https://{ha,grafana,alarms,control,currency,intercom,secrets,vault,passwords,nexus}.home.example.com/`.
Реальные адреса — `secrets/NETWORK.md`. Не пробрасывать на роутере
`8123/8095/8099/6053/6638` и `80/443`.

CT 102 (VPN): команды, которые перезапускают ocserv/nftables/ssh/сеть, —
только отсоединённо (`pct exec 102 -- systemd-run --unit=<name> <команда>`,
затем `journalctl -u <name>`): синхронный запуск рвёт связь владельцу,
сидящему через ocserv `full`.

## Android: обновление через App Distribution

Приложение обновляется само из Firebase App Distribution, но установку
подтверждает человек. Первый запуск на телефоне:

1. Открыть **Настройки → Система → Проверить обновления**, убедиться, что
   показана текущая версия.
2. Нажать **Войти** и войти в тот Google-аккаунт, который приглашён в группу
   тестировщиков `admins` (Firebase App Distribution хранит вход сам, пароль
   приложение не видит).
3. Когда появится доступная версия с релизными заметками, нажать
   **Обновить** и разрешить установку из этого источника в системном окне.

Дальше проверка идёт при выходе приложения на передний план не чаще раза в
6 часов; строка в настройках проверяет сразу. Автоматических установок нет.
Детали — `projects/mobile/android/README.md` (In-app updates).

## Проверка

```bash
mise run test                # hermetic; стенд не трогает
mise run test:e2e            # live HA/BLE read-only; нужны HA_URL, HA_TOKEN
STATION_E2E_MUTATE=1 mise run test:e2e
STATION_E2E_AUDIO=1 mise run test:e2e
```

```bash
mise run kubectl -- get kustomizations -A
mise run kubectl -- -n flux-system get configmap home-app-images -o yaml   # pins
mise run kubectl -- -n flux-system annotate kustomization/<name> \
  reconcile.fluxcd.io/requestedAt="$(date +%s)" --overwrite
mise run admin:ingress-verify
```

Откат приложения — не `kubectl rollout undo`: `flux suspend` Kustomization,
revert pins-коммита в `deploy/home-apps`, `resume` (`mise run rollback <unit>`
печатает план). `app-ha-executors` — один Kustomization на scheduler,
`ha-bridge`, `ha-control`, `ha-scenario`; режимы и реплики — в Git, учения —
через `flux suspend` + `deploy.sh` (README scheduler). `app-voice-runtime` —
`HelmRelease/runtime` с `remediation.strategy: rollback`; аварийный путь —
`helm rollback runtime <revision>`.

Не запускать второй writer для HA/MA/SQLite: один Deployment — одна replica,
Recreate; Helm rollback state не откатывает.

## Внешний heartbeat (dead-man switch)

`Watchdog` Alertmanager пингует Cloudflare Worker `solutions/heartbeat`
(контракт — его README). Приватные значения —
`secrets/home/heartbeat.env` (`CLOUDFLARE_ACCOUNT_ID`, `CLOUDFLARE_API_TOKEN`,
`KV_NAMESPACE_ID`, `PING_TOKEN`, `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`);
Alertmanager читает URL и токен из OpenBao `secret/k8s/monitoring/heartbeat`.

```bash
node --test solutions/heartbeat/src/*.test.js
mise run admin:heartbeat                 # деплой Worker
mise run admin:heartbeat -- --secrets    # + секреты Worker
mise run kubectl -- -n monitoring annotate externalsecret alertmanager-telegram \
  force-sync="$(date +%s)" --overwrite
```

Ротация `PING_TOKEN`: env → `admin:heartbeat -- --secrets` → запись в
OpenBao. Смена Telegram-бота — то же плюс
`secret/k8s/home-assistant/assistant-telegram` и
`secret/k8s/agent-host-personal/telegram`, чтобы heartbeat, отчёты
mcp-gateway и личный ассистент остались на одном боте. Outage-тест — silence только на `Watchdog`:

```bash
mise run kubectl -- -n monitoring exec alertmanager-monitoring-alertmanager-0 -c alertmanager -- \
  amtool silence add alertname=Watchdog --duration=25m \
  --comment="heartbeat outage test" --alertmanager.url=http://127.0.0.1:9093
```

Через `GRACE_SECONDS` + cron-тик приходит «дом молчит»; после истечения
silence первый ping даёт recovery.

## Станция / Pulsar

```bash
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh status'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh log 100'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh restart'
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh disable'  # вернуть maind
adb -s 192.0.2.13:5555 shell '/data/pulsar/ctl.sh enable'
adb -s 192.0.2.13:5555 shell '/data/pulsar/pulsar --version'
```

Откат на `pulsar.prev` — только на станции, не через CI (updater предлагает
лишь более новые версии); атомарно, не поверх работающего файла:

```bash
adb -s 192.0.2.13:5555 shell 'cd /data/pulsar && cp -p pulsar.prev pulsar.rollback && mv pulsar.rollback pulsar && /data/pulsar/ctl.sh reload'
```

`mise run rollback pulsar` печатает эту команду, станцию не трогает.

Со скриптами Bluetooth-режима (`supervise.sh` / `ctl.sh` из установщика) короче
`/data/pulsar/ctl.sh rollback`: он под тем же замком возвращает Bluetooth штатному
`bluealsa-aplay` и ставит `.prev`. Команда выше тоже безопасна: перед запуском другого
бинарника супервизор сам выполняет `ctl.sh bt-restore` и при ошибке ничего не запускает
(контракт — `projects/station/pulsar/docs/bluetooth.md`).

Локальный endpointing (экспериментальный) задаётся ключом
`local_endpointing=` в `/data/pulsar/state.conf` (по умолчанию `1`) и переживает
обновление из HA, `deploy.py`, откат и reboot. Выключить — `local_endpointing=0`
при остановленном Pulsar (`ctl.sh reload --stop`, правка, `ctl.sh reload`);
`PULSAR_LOCAL_ENDPOINTING=0`/`1` у процесса перекрывает файл на один запуск.

При возврате на stock (`ctl.sh disable` или crash-loop) снова откроется
`quasar-server :31116` без auth — перед возвратом закрыть порт правилом INPUT.
StationCancel без речи — HA-конфиг, не бинарник.

Модель wake word меняется отдельно от бинарника; текущая и профили отката —
`STATE.md`. Откат на профиль (подставить LAN-адрес HA):

```bash
mise run secrets:exec -- -P station exec -- \
  python3 projects/station/tools/wakeword-personalize/deploy.py \
  --ha-url http://192.0.2.28:8123 \
  --profile projects/station/configs/wakeword-v27.json
```

После рестарта Pulsar MA переподключается сам (~3 с). Если
`media_player.iandeks_stantsiia_midi` остаётся `unavailable` — один рестарт
add-on MA (`hassio.addon_restart`, `addon: d5369777_music_assistant`), без
рестарта HA.

```bash
projects/station/scripts/station-status.sh
projects/station/scripts/restore-ota-fortress.sh   # осторожно, откат
```

### Релиз и деплой Pulsar

Полная процедура — `projects/station/pulsar/RICARDO.md`, «Релизы и деплой»;
версия — решение 60. Кратко:

1. Обычный PR, squash после зелёного `ci-ok`; `VERSION` руками не правится.
   PR только собирает; merge собирает заново и публикует
   `ghcr.io/proflyder/pulsar-firmware:<version>` и `latest` с provenance.
2. `station-updater` в K3s видит новую версию в `ImagePolicy/pulsar-firmware`
   (скан раз в 10 мин, после merge сразу через Receiver) и ставит её через
   HA `update_entity` + `update.install`, ждёт `installed_version == version`
   и 90 с стабильности. Журнал: `mise run kubectl -- -n home-assistant logs
   deploy/station-updater`.
3. Немедленно — кнопка HA `input_button.station_firmware_update` (заодно
   снимает пометку failed) или `gh workflow run deploy-now.yml`.
4. Сломанный релиз — revert-коммит в `develop` (см. «Откат» ниже) или
   «Пересобрать и задеплоить сервисы» с галочкой `pulsar`. Пометку failed
   `station-updater` хранит в `ConfigMap/station-updater-state` и после
   рестарта пода откатанный станцией релиз повторно не ставит.

Sync upstream — патчем, см. `AGENTS.md` («Вложенные upstream-репозитории»).

## Egress / карантин станции

```bash
adb -s 192.0.2.13:5555 shell 'iptables -S EGRESS_GUARD; ip6tables -S EGRESS_GUARD6'
adb -s 192.0.2.13:5555 shell /data/quasar/egress-guard.sh
adb -s 192.0.2.13:5555 shell /data/quasar/egress-guard-off.sh
adb -s 192.0.2.13:5555 shell /data/quasar/yandex-block.sh
```

Guard разрешает LAN/DHCP/NTP и при `ALLOW_GITHUB=1` (по умолчанию) `tcp/443`
к диапазонам GitHub из `GITHUB_NETS` в скрипте (для updater'а); остальной
WAN и Яндекс — DROP. Снятие guard не снимает Яндекс-блок/OTA.

## Артефакты GHCR и CI-релизы

PR CI только собирает и тестирует; merge в `develop` собирает затронутые
юниты и публикует версионные артефакты (решение 79). Карта воркфлоу —
`TESTING.md` (CI). Профилактика уехавшей базы — `mise run pr:merge <N>`
(`GIT.md`).

`publish-oci.sh` отказывается перезаписать существующий тег версии другим
содержимым: такой merge-job красный, нужен коммит по путям юнита или подъём
`VERSION` floor. Уже опубликованный сломанный тег чинится только явной
пересборкой (`replace_artifacts`).

Релиз native-юнита запускает только изменение его собственных путей
(`publish_when`, иначе `paths`). Общие входы (`MODULE.bazel`, `Cargo.lock`,
`platform/mise-tasks/**`, `_native.yml`) пересобирают и тестируют юнит, но не
публикуют и не деплоят его: иначе версия не растёт, а байты меняются.

Честная пересборка: Actions → «Пересобрать и задеплоить сервисы»
(`deploy-services.yml`) на `develop`. Галочки групп — `platform/ci/rebuild.mjs`,
поле `units` — точные id. `replace_artifacts` позволяет новым native-байтам
заменить опубликованный version-тег; образы получают тег `1.0.<N>` текущего
`develop` заново (Flux видит новый digest через `digestReflectionPolicy: Always`).

Публикуют только develop-пути: `_unit-publish.yml` и `_native-publish.yml`
вызываются из `_deploy-home.yml` и `deploy-services.yml`, их publish-job'ы
стоят под `github.ref == 'refs/heads/develop'`; у PR CI нет
`packages: write` и `attestations: write` (`publishPermissionProblems`,
`mise run ci:units`).

### Откат

Откат сервиса или прошивки — revert-коммит в `develop` обычным PR: merge
публикует новую версию с прежним кодом, Flux и `station-updater` ставят её как
любой релиз. Версии только растут, «вернуть старый тег» нельзя. Ручная правка
пина в `deploy/home-apps` (`pins/home-app-images.yaml`) живёт до следующего
скана Flux: `ImageUpdateAutomation` перезаписывает пин последним тегом
`ImagePolicy`, то есть ручной откат пином перезатирается в течение 10 минут.

Что приехало: summary job'а `images / <unit>` в прогоне `deploy-home`, коммит Flux в `deploy/home-apps`, configmap
`home-app-images`, для релиза `runtime` — `mise run helm -- -n home-assistant history runtime`.

Уборка — `_cleanup.yml` (джобы `ghcr` и `fad`), триггеры `cleanup.yml`
(ежедневно) и `cleanup-manual.yml` (`dry_run` по умолчанию `true`). Политика —
в коде скриптов; локальный dry-run на фикстурах:

```bash
node platform/ci/ghcr_cleanup.mjs \
  --fixture platform/ci/testdata/ghcr-versions.json --now 2026-11-04T00:00:00Z
node platform/ci/fad_cleanup.mjs \
  --fixture platform/ci/testdata/fad-releases.json --now 2026-11-04T12:00:00Z
```

`ghcr` не удаляет digest'ы, на которые ссылаются пины в `deploy/home-apps`
(`pins/home-app-images.yaml`, читается через API, без него уборка падает), и
версию с наибольшим тегом каждой `ImagePolicy`
(`flux/image-automation/policies/images.yaml`).

`ghcr` без права удаления требует секрет `GHCR_CLEANUP_TOKEN`; `fad` — роль
Firebase App Distribution Admin у сервис-аккаунта и OIDC-роль OpenBao
`android-cleanup` (`configure.py`, применяется `mise run admin:openbao-bootstrap`).

## Reboot

```bash
ssh -F ~/.ssh/home-lab/config pve 'qm reboot 100'   # HAOS
ssh -F ~/.ssh/home-lab/config pve 'qm reboot 101'   # K3s
```

После reboot проверить HA, K3s pods, Grafana, HTTPS ingress, Sendspin и
Pulsar. Аварийный доступ к PVE — LAN/Wi-Fi.

## Backup

Все цели — `mise run backup:list` (реестр `platform/ops/backups.mjs`).
Proxmox: ночной vzdump `nightly` (04:00), storage `backup`.

```bash
ssh -F ~/.ssh/home-lab/config pve 'pvesh get /cluster/backup; pvesm list backup | tail'
ssh -F ~/.ssh/home-lab/config pve 'vzdump 101 --storage backup --mode snapshot --compress zstd'
ssh -F ~/.ssh/home-lab/config pve 'qmrestore /mnt/pve/backup/dump/<archive> <new-vmid> --storage local-lvm'
```

Проверочный restore — в новый VMID без сети (`--unique`, отключить `net0`),
не поверх живой VM. HA full backup — HA UI/Supervisor (automatic encrypted
backup 03:30, 3 копии). K3s — `KUBERNETES-OPERATIONS.md`, `REBUILD.md`. Не
удалять: `/srv/k3s/volumes/*`, `/srv/k3s/recovery`, `secrets/`, `backups/`.

### Offsite backup (Google Drive + restic)

K3s-узел, `offsite-backup.timer` 04:45 → restic `rclone:gdrive:home-offsite-v2`
(scope `drive.file`: rclone видит только файлы своего OAuth client).
Устройство, лимиты, retention и restore —
`projects/home/backup/offsite/README.md`.

```bash
mise run admin:offsite-install
mise run admin:pve-backup-install
mise run backup:status offsite-restic
mise run backup:verify offsite-restic --yes
```

Приватные входы — OpenBao `secret/infra/backup` (`offsite/*`, fnox-профиль
`offsite`); файлы `home/offsite-rclone.conf` и
`home/offsite-gdrive-client.env` — через `mise run secrets:file`
(каталог — `SECRETS.md`). Новый
OAuth-токен: `rclone authorize drive <base64 JSON {"client_id","client_secret","scope":"drive.file"}>`,
собрать `[gdrive]` в `offsite-rclone.conf`, переустановить. Смена client =
новый репозиторий (drive.file не видит файлы другого client).
