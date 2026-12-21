# DECISIONS — ключевые решения

Формат: решение — причина — ограничение. Номера стабильны: на них ссылаются
код и CI (`DECISIONS 36`, `54`, `55`, `60` и др.), не перенумеровывать.
Факты — `STATE.md`; восстановление — `REBUILD.md`; секреты — `SECRETS.md`.
Меняется решение — обновить этот файл и `STATE.md`.

1. **Pulsar вместо штатной Алисы.** Полный контроль, локальный STT/TTS,
   HA Assist, egress-quarantine. `maind` остановлен; гибрид не поддерживается.
2. **Proxmox + HAOS VM + Ubuntu/K3s VM.** HAOS — Supervisor/add-ons;
   K3s — voice/ассистенты/observability; обновляются независимо.
3. **Wi-Fi 4-address/WDS uplink, Ethernet fallback.** `vmbr0` сохраняет L2,
   VM IP/URL не меняются, NAT/PCI passthrough не нужны. Оба uplink
   одновременно в мост не подключать.
4. **Собственный VPN + приватные HTTPS-имена, не публичный HA.** Наружу —
   только `443/tcp+udp` на ocserv (сертификат или пароль + TOTP). Сервисы —
   Traefik в K3s, wildcard Let's Encrypt (DNS-01) под приватным суффиксом,
   allow-list LAN/VPN; DNS указывает на LAN-адрес.
5. **STT/TTS локально.** GigaAM primary, Whisper fallback, Piper; ассистент —
   только свободная речь. Облако видит текст, но не аудио.
6. **Ассистент не владеет state.** Расписания — scheduler (решение 10),
   громкость/музыка — HA; локальные intents работают без LLM.
7. **MA + Spotify Connect.** MA — локальный хаб, Connect — телефон, Pulsar —
   Sendspin-плеер. Один аккаунт = один stream-slot.
8. **BLE gateway — аварийный provisioning.** Работает без Wi-Fi и облака
   (GATT: SSID/PSK/token).
9. **OTA/ADB fortress + egress guard.** Защита от OTA, сброса и закрытия ADB;
   публичный WAN и Яндекс закрыты. Factory reset сносит защиту.
10. **Расписания — canonical scheduler, звук — HA.** `solutions/scheduler`
    владеет будильниками/таймерами/напоминаниями; `ha-bridge` исполняет
    очередь `home`; голос и Android работают через Connect API.
11. **Recovery — локально + offsite** (HA/K3s/PVE/станция, проверка SHA-256).
    Factory-образа Midi нет; OTA-блок не заменяет recovery.
12. **Монорепозиторий + Bazel.** Hermetic build, тесты рядом с кодом. Языки —
    решения 35 и 41.
13. **Home-сценарии — метка HA `scenario`.** Скрипт попадает в каталог только
    с этой меткой; иконки/комнаты/имена — лишь отображение.
14. **Reminder-грамматика — один слот `{text}`** до или после даты/времени;
    два фрагмента вокруг даты осознанно не распознаются.
15. **SSH станции — ключ, пароль как аварийный fallback.** ADB/SSH — только LAN.
16. **Источник истины расписаний — scheduler, не HA-helper'ы.** Заметки
    остаются в `todo.notes`.
17. **Сервисы K3s — digest-пины образов.** Bazel `rules_oci` (distroless,
    base по digest), `ghcr.io/proflyder/<name>@sha256:…`,
    `imagePullPolicy: IfNotPresent`. Применяет Flux (решения 53–55).
18. **OpenBao — единственный секрет-сервер.** Raft на локальном Retain-PV,
    audit в stdout → Loki (полный диск не блокирует запросы). Auto-unseal —
    встроенный `static` seal с ключом в Secret на том же узле: перезагрузка
    без человека; риск принят владельцем, внешний KMS/HSM/TPM не вводим; ключ
    не входит в snapshot и хранится offsite отдельно. Человек — `userpass` +
    TOTP, `admin` без `sys/seal`/`raw`/`rekey`; CI — GitHub OIDC только для
    станции (`deploy-station`, TTL ≤ 15 мин) и Android; поды — Kubernetes auth
    (`secret/k8s/*`). Root-токен отозван, recovery keys — офлайн.
19. **Git — только PR, squash и `ci-ok`.** Merge запускает `deploy-home`
    (сборка и публикация версий), применяет Flux. Откат — revert pins/PR, не
    `kubectl rollout undo`.
20. **Pulsar — релизы из монорепо, выкатка через HA updater.** Любое
    смерженное изменение `projects/station/pulsar/**` — релиз: `deploy-home`
    собирает его и публикует
    `ghcr.io/proflyder/pulsar-firmware:<version>` и `:latest` (решения 60, 79);
    GitHub Releases и теги не используются. Ставит её `station-updater` в
    K3s (решение 77) через HA `update.install` без approve и проверяет версию. Откат — на станции (`.prev` + `ctl.sh reload`), не CI.
    Egress станции: HTTPS только к диапазонам GitHub, остальной WAN — DROP.
21. **Currency bot — Rust-бэкенд без своего бота, токены в OpenBao.** SQLite,
    алерты в канал курсов токеном бота личного ассистента, только
    `sendMessage`: ассистент держит long-poll того же бота, поэтому
    `setWebhook`/`deleteWebhook`/`getUpdates` в currency-bot запрещены
    (тест). Команды и вопросы о курсе — ассистент через `currency_*`
    mcp-gateway; входящего публичного пути нет; API — LAN/VPN. Деплой —
    Flux по pins (решение 54).
22. **Один MCP-шлюз, перезапуск только с подтверждением.** Инфра-диагностика —
    только через `solutions/mcp-gateway`; у ассистентов нет SA-токена и kubectl.
    Группы `infra.read`, `infra.fix` (единственная мутация — rollout restart
    из каталога, prepare → confirm, TTL 90 с, cooldown 5 мин) и `infra.report`
    (фиксированный получатель). Self-disrupting цели (`mcp-gateway`)
    патчатся с задержкой, чтобы ответ успели озвучить. HAOS/MA/станция —
    только чтение. RBAC `patch` с `resourceNames` обязан совпадать с каталогом
    (contract-тест). Отчёты — отдельный инфра-бот.
23. **Внешний dead-man switch — Cloudflare Worker (`solutions/heartbeat`).**
    Alertmanager шлёт `Watchdog` в Worker, тишина дольше grace уходит в
    Telegram тем же инфра-ботом — без стороннего мониторинга. Компромисс:
    токен бота хранится ещё и в Worker secrets; при ротации обновлять оба места.
24. **Offsite backup — Google Drive + restic, ключи отдельно.** Drive без
    привязки карты (перерасход невозможен), scope `drive.file`; R2 отклонён —
    нет жёсткого лимита расходов. Шифрование на узле, лимиты 2 GiB за запуск и
    5 GiB на репозиторий. Вывозится только восстановимое (raft snapshot,
    SQLite, ledger, зашифрованный backup HA); `secrets/`, CA, VPN-ключи,
    seal/recovery keys — никогда (скрипт отказывает `*seal*`/`*recovery*`/
    `*.key`). Пароль restic — в password manager вне дома.
25. **Голосовой профиль — ручной режим.** Истина —
    `input_select.home_voice_profile`, меняется только явно (голос, дашборд,
    Android). Не выводится из фразы/времени, автовозврата нет; влияет только на
    свободную речь. Ошибка чтения — отказ, не догадка.
26. **Личный ассистент видит только личный профиль bb.** Рабочие и неизвестные проекты
    отфильтрованы шлюзом и неотличимы от несуществующих. Запуск агента —
    prepare → подтверждение → confirm (TTL 90 с).
27. **Рабочая речь — только в рабочий экземпляр, fail-closed.** Ошибки bb не
    откатываются в личный.
28. **bb доступен домашним сервисам только через плагин и SSH forced
    command.** HTTP плагина слушает loopback на CT 103 (токен + HMAC);
    `mcp-gateway` ходит по SSH с ограниченным ключом, pinned `known_hosts` и
    forced command. Маршрут через bb Connect закрыт.
29. **Встроенный MCP bb не используется для голоса:** он all-or-nothing —
    нельзя ограничить проекты/профиль и выдать короткий отказ. Вместо него —
    тонкий плагин с явным контрактом.
30. **Свой credential provider вместо Windows autologon.** Прошивка не
    отличает WoL от кнопки; вход разрешает HA одноразовым грантом до WoL.
    Без гранта — обычный вход по PIN. `solutions/windows-logon-provider`.
31. **Грант только по назначению: `logon` — после холодной загрузки,
    `unlock` — заблокированная сессия того же пользователя.** Режим — чистая
    функция от сценария, WTS-сессии и аптайма (Windows 11 вызывает
    `CPUS_LOGON` и при блокировке). MAC включает purpose, одно назначение не
    выполняет другое; ошибка запроса — отказ.
32. **`wakegrant` — отдельный сервис, не часть `mcp-gateway`.** Plain HTTP в
    LAN с HMAC в обе стороны поверх серверного nonce, fail-closed; грант
    одноразовый, 180 с, SQLite. Контракт —
    `packages/contracts/wakegrant/PROTOCOL.md`.
33. **Заменено решением 39.**
34. **Windows-бинарники — публичные OCI-артефакты в GHCR через ORAS.**
    Установка по digest после `sha256sum -c` и `gh attestation verify`. Тег
    версии неизменяем по содержимому. GitHub Releases отклонены (смешали бы
    продукты монорепо), Maven/NuGet — требуют авторизации даже на чтение.
    Новый пакет GHCR может создаться приватным — публичность включается один
    раз в UI.
35. **Язык — по месту исполнения.** Сервисы K3s и деплой-инструменты — Rust
    (один конвейер Bazel → OCI). Хостовая обвязка до ~200 строк без протоколов
    и криптографии — shell или Python stdlib, больше — Rust-бинарник по digest.
    CI-обвязка — JS (`actions/github-script`, модули `platform/ci/`,
    `node --test`, без npm). Инструменты сборки Bazel — язык стека в
    exec-конфигурации (Android — Kotlin), сборка не зависит от `python3` хоста.
    Python — ML wake-word, dev-утилиты станции, проверки YAML, live-e2e.
    Существующие операторские Python-скрипты переписываются только вместе с
    существенной переделкой. Go в репозитории нет.
36. **Заменено решением 79** (сборка и публикация на merge).
37. **Pulsar — first-party код в монорепо** (AGPL-3.0). Upstream вливается
    вручную патчем (`AGENTS.md`), автоматического fork-sync нет. Имя пакета
    `proflyder/pulsar-firmware` зашито в `pulsar_update::UPDATE_REPO`
    установленной прошивки — не переименовывать. Релиз — решение 20.
38. **Pod template аннотируется хешем отрендеренного юнита, а не
    git-ревизией** (`proflyder.dev/rollout`, `BUILD_ID` маскируется). Причина:
    ревизия перезапускала все pods на каждом merge. ESO-Secret'ы в хеш не
    входят.
39. **Windows-провайдер — Rust на Bazel без Visual Studio.**
    `x86_64-pc-windows-gnu` + герметичный zig `cc_toolchain`; `bindings.rs`
    генерируются `windows-bindgen` и закоммичены. Два патча rules_rust (Bazel
    не отличает gnu от msvc) — перепроверять при обновлении. PE-таймстемп
    обнуляется ради неизменяемых тегов. Сеть — WinHTTP, не `reqwest`/`tokio`:
    техническое исключение из решения 40 (стек ОС внутри LogonUI). Журнал —
    свой слой `tracing` (контракт LogonUI, без stderr).
40. **Единый Rust workspace и общий core-слой.** Один `/Cargo.toml`,
    `/Cargo.lock`, `/rust-toolchain.toml`, `@crates//`; пины — в
    `[workspace.dependencies]`, линты — `[workspace.lints]`. Код с двумя
    потребителями — `packages/rust/` (без `projects/**` и проектных
    endpoint'ов). Стандартные крейты (`tokio`, `tracing`, `thiserror`/`anyhow`,
    `clap`, `serde`, `axum`, `reqwest`+`rustls` и т.д.) вместо самописных.
    Исключения: WinHTTP в logon provider, `libc`/`unsafe` в DSP/FFI Pulsar.
    Имя ассистента не используется в идентификаторах — общие крейты `home-*`.
41. **Сервисы платформы — Rust поверх общего core-слоя.** Мотив —
    архитектура, не ресурсы: общие config/healthcheck/backoff/SQLite/клиенты,
    типизированные контракты, чистый домен без I/O. Слои solution: `domain`,
    `store`, `api`, `bin`; wire-схема не служит доменной моделью и схемой БД.
    RPC — `connectrpc` + `buffa` (Connect JSON/binary и gRPC-Web на одном
    listener; `tonic` Connect не умеет). Bearer — через
    `connectrpc::Interceptor`, иначе gRPC получает `Unknown` вместо
    `Unauthenticated`. Эталон контракта — golden-фикстуры `testdata/contract/`.
42. **Менеджер паролей — self-hosted Vaultwarden** (LAN/VPN): бесплатно,
    данные дома. OpenBao остаётся источником машинных секретов, Vaultwarden
    получает копию. Регистрация закрыта, egress только DNS.
43. **MCP-контракт mcp-gateway сверяется семантически** (объекты —
    подмножества, массивы — точно, SSE-обрамление — побайтно): `rmcp` не
    эмитит часть полей прежнего SDK. Auth, health, `/metrics`, `/v1/voice/*` —
    побайтно. Реализация — `packages/rust/home-contracttest`.
44. **Рабочее место и CI — из `mise.toml`, секреты — из OpenBao.** Версии и
    `mise.lock` — одна точка; Bazel герметичен через `MODULE.bazel`. Новая
    машина — `mise run setup`. Каталог путей (только имена) — в Git,
    сверяется `mise run secrets:check`.
45. **Публичный TLS — системный CA-бандл через `home-tls`.** `reqwest` с
    `rustls-no-provider`: прошивка задаёт свои корни, а Cargo унифицирует фичи
    workspace, поэтому встроенные корни включать нельзя. Пустой бандл — ошибка
    на старте; публичные клиенты — только `home_tls::public_https_client()`.
46. **Определения сценариев хранит scheduler, исполняет `ha-scenario`.**
    Один владелец расписаний (решение 10): time-триггеры — строки `schedules`
    очереди `scenario`. Scheduler только валидирует. `GetStatus` различает
    наличие хранилища и deployment-флаг `SCENARIO_EXECUTION`, а не угадывает
    по живым подам.
47. **Бытовые сценарии — нативные определения scheduler, не HA-скрипты.**
    Голос вызывает `RunScenario` по точной метке. Сид идемпотентен и не
    перезаписывает существующие определения (правки владельца сохраняются).
48. **Секреты для локальных скриптов — fnox через `mise run admin:*`.**
    `fnox.toml` — только ссылки на OpenBao; файловые секреты — во временных
    файлах 0600, удаляемых после команды. `secrets:file` — запасной путь.
    `rclone.conf` офсайта не передаётся (rclone на узле обновляет OAuth сам).
48a. **Звонок телефон ↔ колонка — WebRTC P2P, сигналинг `solutions/intercom`.**
    Кластер не пересылает звук; сервис держит эфемерное состояние и релеит
    SDP/ICE. Connect по HTTP/1.1 (unary + server-streaming `Watch`), потому что
    bidi требует HTTP/2. Identity — из токена, не из запроса. Контракт
    симметричный; TURN добавляется конфигом `GetIceConfig` без смены клиентов.
49. **Кэши Actions пишет только `develop`** (`warm-android`, `warm-rust` в
    `deploy-home`); PR только восстанавливают: PR-кэш не виден другим PR, но
    занимает общий лимит 10 ГБ. Rust disk cache один (`warm`): публикация
    образов (`_unit-publish.yml`) его только читает, своих кэшей по юниту
    не пишет — 7 таких кэшей по ~1.8 ГБ вытесняли Android-кэш, и Android PR
    собирался с нуля.
    После сохранения `warm-android` и `warm-rust` удаляют старые записи своего
    семейства на `develop` (`platform/ci/cache_prune.mjs`, action
    `cache-prune`, `actions: write`): остаётся только самая новая.
    Сохранённая сейчас и более новые записи (параллельный деплой) не
    удаляются. Семейства разделены, `bazel fetch` не
    используется (тянет все toolchain), disk cache ограничен GC. APK
    собирается один раз без секретов (`google-services.json` не секрет);
    подпись и Firebase — только в `_android-release.yml` с Environment
    `Android`, поэтому PR из форков проходят основную проверку.
50. **Android-only Bazel-флаги — `platform/android/android.bazelrc` под
    `--config=android`.** Корневой `.bazelrc` — глобальный вход планировщика
    (правка запускает все юниты). Без конфига сборка падает на анализе, а не
    собирает молча APK другого ABI.
51. **Проверки и образы юнита — один job** (`_unit.yml`): нет второй сборки и
    холодного Bazel-сервера. Attestation — статические шаги по индексу образа
    (action принимает один OCI-subject). Python-юниты без образов — один job.
52. **CI читает артефакты через домашний Nexus.** Наружу (через Cloudflare
    Tunnel) — только `/repository/*` с лимитами; UI/REST — за allow-list. У CI
    только роль чтения. Без `NEXUS_HOST`/секрета (форки) или при недоступном
    Nexus сборка идёт напрямую.
53. **Чувствительная инфраструктура — pull-based GitOps на Flux.** Bootstrap —
    source/kustomize/helm-controller, read-only deploy key из OpenBao; image
    и notification controllers Flux ставит сам (решение 76); у CI
    нет admin-доступа к кластеру. Cloudflare DNS — ручной шаг.
54. **Все деплой-юниты приложений катит Flux, CI только публикует версии.**
    Job `images` собирает затронутые образы и публикует тег
    `1.0.<число коммитов develop>` (решение 79); Flux image automation (решение 76)
    пишет digest в ветку `deploy/home-apps`; Flux читает её как
    `ConfigMap/home-app-images`. У CI
    нет VPN/OpenBao/kubeconfig на этом пути. Режимы исполнителей — в
    Git-патче, не side effect деплоя. Откат — `flux suspend` + revert pins;
    PVC несут `kustomize.toolkit.fluxcd.io/prune: disabled`.
55. **Входящего доступа CI в K3s нет.** `deploy-home` не применяет объекты
    (jobs: `plan`, `images`, `native`, `notify-flux`, `warm-*`;
    `station-updater` в кластере).
    VPN-группа `ci` и `443` остаются только для Android OIDC. Аварийные
    admin-инструменты (`scheduler/deploy.sh`,
    `external-secrets/deploy.sh`) сохранены; штатный путь — merge → publish → Flux.
56. **Wake word обучается только с нуля** (`--from-scratch`): дообучение во
    всех экспериментах ухудшало recall, малый LR и замороженный BatchNorm не
    помогают. Рецепт — `WAKE-WORD.md`.
57. **Конфиг ассистента — ConfigMap экземпляра agent-host из Git.** Overlay
    `projects/home/kubernetes/agent-host/<instance>` (persona, промпты, навыки,
    `agent.yaml`) проверяется тестами чарта и `runner_tests`; отдельного образа
    конфига и drift-sidecar нет (до решения 75 — образ `hermes-config`).
58. **Конфиг HA доставляется in-cluster pull-синхронизацией
    (`solutions/ha-config-sync`), а не CI-over-VPN.** У CI нет постоянного пути
    в LAN, а разовый job не лечит drift. Применение — staging, бэкап,
    `check_config`, откат при ошибке; restart HA — только вне звонящего
    будильника. `configuration.yaml`, `secrets.yaml`, `scenes.yaml` недоступны.
59. **Один триггер на воркфлоу, логика — в reusable.** `github.event_name`
    внутри reusable — событие вызывающего, ветвление по нему давало неверные
    ветки; вызывающий передаёт явные inputs. `ci-ok` остаётся job в `ci.yml`,
    имя `deploy-home.yml` не меняется (внешние контракты). Проверяет
    `check_units.mjs`.
60. **Версия native-юнитов вычисляется, а не бампается.** `VERSION` —
    `major.minor`; patch — число коммитов по путям юнита в `HEAD^1`
    (`platform/ci/version.mjs`). Merge-ref и squash-commit имеют одного первого
    родителя, поэтому версия PR-бинарника совпадает с релизной; promotion берёт
    её из аннотации `org.opencontainers.image.version`. Релиз — любое
    смерженное изменение юнита. Релиз запускают только собственные пути юнита
    (`publish_when`, иначе `paths`): общие входы пересобирают и тестируют юнит,
    но не публикуют его, иначе версия не растёт при изменившихся байтах. PR CI
    отдельно проверяет, что вычисленная версия не занята другим содержимым.
61. **Ручная пересборка — отдельный `deploy-services.yml`**, через те же
    reusable-пути и promote-контракт. Автодеплой работает только на байтах PR;
    пересборка — явное исключение (`replace_artifacts`), чтобы можно было
    исправить сломанный immutable-тег.
62. **Чат приложения — прокси шлюза в экземпляр ассистента.** `mcp-gateway`
    `/v1/chat/*` проксирует в agent-host экземпляра из справочника
    (`assistants.yaml`), история — в экземпляре (решение 74). SQLite шлюза
    осталась только источником разовой миграции.
63. **Use case в Android — только с логикой.** Класс в
    `features/*/impl/domain` существует, если добавляет правило поверх
    репозитория; сквозные обёртки не заводятся — ViewModel берёт интерфейс
    репозитория напрямую.
64. **Данные Android-фичи — репозиторий над `EntityStore` в области фичи.**
    Репозиторий (`core/data` `EntitySource`) — единственный источник правды:
    `StateFlow` сущностей и состояния загрузки, мутации обновляют стор по
    ответу сервера (вкл/выкл и удаление — оптимистично с откатом), фоновая
    синхронизация не затирает локальные записи. Самодельные события
    «данные изменились» убраны: списки, редакторы и главный экран подписаны на
    стор. Репозитории живут в Metro graph extension фичи (`FeatureScope`),
    пока есть владельцы (ViewModel, сервис, toolbar-чип) и ещё 5 с после
    последнего; при уходе в фон пустая область очищается сразу. Экран может
    подключать секции других фич через их api (`ScreenSectionKey`) и
    флоу-ViewModel (`flowViewModel`), живущие пока флоу в back stack. Причина:
    один экземпляр данных на все экраны без вечных синглтонов и ручных
    перезагрузок.
65. **Android берёт данные из стора; сервер спрашивается только по сигналу.**
    Показ экрана и смена вкладки запросов не делают. Запрос — первая загрузка
    области фичи, pull-to-refresh, собственные мутации, `SyncSignal`:
    тихий FCM `type=sync` (`entity`, `op`, `id`, без содержимого), который
    scheduler шлёт через phone-push (`POST /v1/push/sync`) после каждой
    мутации и тика движка, кроме устройства из `Home-Device-Id`, и `Stale`
    при возврате приложения из фона дольше `StalenessPolicy` (5 мин).
    Сигнал идёт в репозитории (`core/data` `SyncSignals`), не в ViewModel и
    не через `AppEventBus`. Причина: лишние запросы на каждой вкладке и
    устаревшие данные при изменениях с других устройств и колонки.
66. **CI: параллельные шаги, один Bazel-вызов на job, полный отчёт.**
    Подготовка и независимые проверки идут фоновыми шагами GitHub Actions
    (`background`/`wait-all`); Bazel — один вызов `bazel test --keep_going`
    на job (параллельные вызовы на один output base блокируют друг друга).
    Home-приложение — три юнита и три параллельных job'а: `android-app`
    (APK, `apk_*`-тесты, версия для дистрибуции), `android-app-tests`
    (`android_tests`) и `android-app-lint` (Android Lint и detekt). APK
    собирается под arm64, тесты и lint — под x86_64, общих действий почти
    нет; на 4 vCPU один job без кэша шёл ~28 мин, три job'а — ~16 мин
    (замер 2026-12, PR #568). Каждая проверка доходит до
    конца, job падает в конце со списком всех упавших (`step_report.mjs`,
    `bazel_report.mjs`). Причина: одна ошибка не прячет остальные, меньше
    runner-минут на повторную подготовку. Правила — `TESTING.md` (CI).
67. **История уведомлений — в scheduler, по одному deviceId.** Уведомление и
    запрос поиска телефона живут в той же SQLite, что реестр `push_devices`
    (схема v7): `notifications(id, device_id, type, title, body, deep_link,
    created_unix, read_unix)`, индекс `(device_id, created_unix DESC)`, не
    больше 200 записей на телефон, удаление устройства удаляет его историю.
    phone-push после успешной доставки пишет строку на каждый доставленный
    `deviceId`; `id` записи заранее кладётся в FCM `data`, поэтому повтор
    записи идемпотентен, а ошибка записи не ломает доставку. Чтение и
    мутации — plain JSON рядом с `/v1/push/devices` (`/v1/push/history`), а
    устройство берётся из `Home-Device-Id`, а не из тела. После изменения
    истории scheduler шлёт адресный sync-пуш `entity=notifications` только
    владельцу истории (`targetDeviceId`); если запрос пришёл с самого
    телефона, ему пуш не нужен — у него оптимистичное обновление. Причина:
    история —
    состояние домашнего сервера, а не телефона; `mcp-gateway` по решению 62
    владеет чатом приложения, а не уведомлениями, и локальная DataStore-копия
    расходилась между устройствами и не переживала переустановку.
68. **Пагинация Android — один PagedList и чистый reducer.** Список с курсором
    собирается из `PagedSource`, `PagedList` (единственный владелец
    `StateFlow<PagedState>`) и чистого `PagingReducer` (`Refresh`, `Reload`,
    `LoadMore`, `Retry`), поэтому переходы тестируются без корутин. Правки —
    `ListEdit.Update/Remove/UpdateAll` через `commit` с откатом только своих
    ключей; скрытые ключи фильтруют текущий список и входящие страницы, без
    `pendingDeletes` в репозитории. Общие `PagingIntent`/`ListItemIntent`
    обрабатывает `PagingHandler`, `UndoableRemoval` держит undo поверх
    `UndoWindow`; экран описывает только свои интенты. `PagingBinder` одним
    вызовом связывает RecyclerView, `ConcatAdapter`, `ListStateViews`,
    SwipeRefresh и догрузку, а `SwipeActions` объявляет действия без ручного
    `ItemTouchHelper`. Причина: прежние `Pager`/`PagingDelegate` были тонкими
    обёртками, интенты и undo дублировались в каждом экране.
69. **Доступ приложения — модули, а не роли.** Источник правды — SQLite
    scheduler (schema v10): `app_tokens` (имя, sha256, модули, owner) и
    `access_meta.revision`; plaintext не хранится. Каждый app-эндпоинт
    принадлежит ровно одному модулю: `base` (`GetStatus`, `/v1/me`,
    регистрация push-устройства), `home` (`/v1/catalog`, `EnqueueTask`,
    `CancelTask`), `scenarios`, `alarms_timers`, `intercom_call`,
    `notifications`, `chat`, `vpn`, `system`, `infra_reports` (резерв),
    `alerts` (фильтр alert-сообщений и alert-push), `secrets`
    (`secrets-gateway /v1/secrets/*`), `admin` (`/v1/access/*`).
    Любой действующий токен получает `base`; legacy «Мама» временно —
    все модули, кроме owner-only `admin` и `secrets`, чтобы до UI-PR с
    именованными токенами не
    было регрессий у телефонов/HA/APK; сужение — отдельным решением после
    раздачи именованных токенов; owner —
    все модули, его нельзя отозвать или лишить `admin`. Проверка — общий
    крейт `home-app-auth` в каждом сервисе; ответ без модуля —
    `403 {"error":"module_forbidden","module":"…"}`. Остальные сервисы
    получают snapshot (`GET /v1/access/snapshot`, service-token): refresh 30 с,
    singleflight, fail-closed после 1 ч без успешного обновления;
    sync `entity=access` публикуется, обработка в Android — отдельным PR.
    Причина: один список модулей и одна проверка вместо ролей,
    копипасты и расхождений между сервисами; сервис-к-сервису остаётся на
    отдельном `service_token`, а не на app-токенах. Service-token обязателен
    везде, fallback на legacy нет; scheduler падает, если он совпадает с
    app-токеном. ESO отдаёт только явные ключи, и все они создаются в OpenBao
    до деплоя (`admin:service-token-init`); финализация ротации пишет `""`.
    Push-устройства и VPN-peer'ы привязаны к `token_id` (v9/v10), legacy-строки
    при старте назначаются «Маме», перехват push — тем же FCM-токеном или
    owner'ом, VPN — только owner'ом;
    `EnqueueTask/CancelTask` для `home` ограничены `control`/`home.control`.
70. **Секреты приложения — отдельный owner-only gateway поверх OpenBao.**
    Новый сервис `solutions/secrets-gateway` читает и меняет KV v2 через
    Kubernetes auth роль `secrets-gateway` с отдельным audience (не
    root/operator token). Владелец решил открыть из телефона весь каталог,
    кроме ядра: `openbao/*`, `infra/vpn/client-ca`, `k8s/flux-system/*`,
    `k8s/home-assistant/scheduler-auth`, `k8s/home-assistant/secrets-gateway`.
    Остальные пути, включая `infra/*` и `ci/*`, достижимы. Список задан в
    `manifests/deny.json`; из него генерируется `policy.hcl`, а сервис читает
    тот же файл из ConfigMap, поэтому код и policy не расходятся. Политика:
    read/update/delete на `secret/data/*` (delete — только soft-delete
    версии), read/list на `secret/metadata/*`; destroy, metadata-delete,
    undelete, sys/auth/identity запрещены. Модуль `secrets` — owner-only:
    scheduler store и admin API отказывают не-owner'у, owner имеет его неявно.
    Reveal требует 5-минутную сессию, открытую подписью ключа телефона;
    update/rollback/delete — подпись над точной операцией, CAS и запрет update
    soft-deleted версии (решение 71). Ошибки подписи и кода привязки дают
    экспоненциальный backoff и глобальный лимит; использованные nonce хранятся
    на PVC, поэтому рестарт не replay'ит подпись. API только soft-delete
    последней версии и CAS-запись; destroy отсутствует. Каждый доступ
    логируется без значений и уходит push'ем в phone-push с `module=secrets`
    (owner-устройства). Причина: телефон получает управляемые секреты без
    operator-токена и без расширения прав app-токенов; значения остаются в
    OpenBao, а UI — отдельный PR.
71. **Step-up секретов — ключ, привязанный к телефону.**
    TOTP заменён неэкспортируемым EC P-256 ключом в Android Keystore
    (StrongBox при наличии) с обязательной аутентификацией на каждое
    использование: `timeout 0`, `BIOMETRIC_STRONG | DEVICE_CREDENTIAL` на
    Android 11+, подпись через `BiometricPrompt.CryptoObject`. Привязка —
    одноразовый код из `admin:secrets-device-enroll` (15 минут, хранится
    хешем в OpenBao, single-use, constant-time, с backoff): приложение
    отправляет публичный ключ, цепочку key attestation и код. Сервер проверяет
    цепочку до закреплённых Google Hardware Attestation корней (RSA и ECDSA),
    совпадение `attestationChallenge` с выданным nonce, `securityLevel` TEE или
    StrongBox, публичный ключ листа, verified boot `VERIFIED` и
    `deviceLocked=true` (иначе отказ), затем хранит ключ и device id в
    `k8s/home-assistant/secrets-gateway-device`. Путь скрыт от HTTP API только
    проверкой в коде: `deny.json` его не покрывает, потому что из него
    генерируется `policy.hcl`, а поду нужен доступ. ESO путь не синхронизирует.
    Повторная привязка заменяет ключ, `--revoke` удаляет его, и сервис читает
    ключ на каждый запрос, поэтому отзыв действует без рестарта.
    Challenge — 32 случайных байта, привязанные к token id, действию,
    пути/ключу/версии и сроку 60 секунд; подпись ECDSA-P256 проверяется в Rust
    (`p256`), nonce одноразовый, использованные nonce пишутся на PVC; update
    дополнительно связывает хеш нового значения. Reveal обменивает подпись
    `action=session` на 5-минутную сессию; update/rollback/delete подписывают
    точную операцию. Ключ создаётся с `setUnlockedDeviceRequired(true)`; флаг
    `setInvalidatedByBiometricEnrollment(true)` не действует для ключей,
    разрешающих device credential, поэтому после смены биометрии ключ может
    остаться рабочим, а его отзыв/перепривязка — явные операции. Step-up
    требует Android 9 (API 28), хотя minSdk приложения 26. Причина: код TOTP
    можно подсмотреть или переслать, а ключ не покидает Secure Element и
    каждая операция подтверждается биометрией или паролем устройства.

72. **Ассистент — по экземпляру на назначение.** Личный и рабочий agent-host —
    отдельные процессы, PVC, Telegram-боты и секреты. agent-host деплоится
    общим чартом `projects/home/kubernetes/agent-host/chart` с параметром
    `instance`, Kustomize base и overlay на экземпляр. Экземпляр живёт в
    namespace `agent-host-<instance>` без `hostNetwork`, с default-deny
    NetworkPolicy (DNS и публичный 443) и namespaced `SecretStore`; общая роль
    ESO и `ClusterSecretStore` его путь и namespace не видят. Домены, куда
    ходит CLI-агент, ограничивает CONNECT-прокси внутри agent-host
    (`egress.allow_hosts`), а не NetworkPolicy: она не умеет домены. Доступ —
    только владелец: один числовой id из секрета, чужие апдейты молча
    игнорируются, из групп и каналов бот выходит. Долгоживущих токенов CLI
    нет: владелец один раз входит штатным интерактивным входом CLI в поде
    (`agent-host login`), CLI хранит и обновляет учётные данные в своём
    каталоге настроек на PVC; оболочка их не читает и не передаёт.
73. **Рабочее содержимое экземпляра — из внешнего workspace, не из монорепо.**
    Монорепо держит только общую механику agent-host; всё, что относится к
    назначению экземпляра (инструкции, MCP-серверы, политика инструментов,
    промпты, навыки, домены egress, проект bb по умолчанию), приходит в
    рантайме из клонированного git-репозитория (`workspace`) и из секретов
    OpenBao `k8s/agent-host-<instance>/{workspace,mcp-env}`. Оверлей
    `.agent-host/instance.yaml` только дополняет базовый конфиг и проходит
    те же проверки (аргументы, встроенные инструменты, режимы прав он не
    задаёт вовсе); невалидный оверлей не применяется: экземпляр работает на
    базе и сообщает об этом в `/health` и владельцу. Токены — только в
    секрете экземпляра: git получает токен через askpass, CLI — только как
    переменные окружения, на которые оверлей ссылается `${NAME}`. Управление тредами bb из ассистента ограничивает bb, а не
    клиент: у каждого экземпляра свой SSH-ключ с forced command
    `bb-dispatch --client <id>`, свой HMAC-секрет и список профилей в плагине
    `home-dispatcher`; машина треда выбирается политикой профиля в `profiles`.
74. **Чаты ассистента — одно хранилище в экземпляре agent-host.** Сессии,
    сообщения, вложения и события чатов живут в SQLite экземпляра (крейт
    `home-chat`); приложение (через прокси mcp-gateway), Telegram и голос —
    только окна в него, поэтому чат из Telegram сразу виден в приложении и
    наоборот. У каждого экземпляра одна системная сессия «Колонка», в неё
    идёт весь голос; в голосовой ход попадает только окно последних ходов с
    ротацией сессии CLI и механическим пересказом, полная история хранится.
    Ходы одной сессии ставятся в очередь, а не отклоняются. Старое хранилище
    шлюза только читается для разовой миграции и не удаляется до отдельного
    решения.
75. **Личный ассистент — agent-host, Hermes выведен (2026-11).** Голос
    личного профиля, вкладка «Личный» приложения, личный Telegram-бот (тот же
    токен), ответы на алерты (цитата → `quote_context`, навык `alert`),
    отчёты (`report`) и HA conversation-агент `conversation.assistant` идут в
    `agent-host-personal`. voice-proxy — отдельный Deployment релиза
    `runtime` (Flux `app-voice-runtime`), таблица маршрутов без `legacy`;
    панель приложения — `/v1/assistant/*`. Чаты приложения переносятся
    миграцией шлюза из `chat.db`/`chat-personal.sqlite` (маркер `.migrated`,
    источник не удаляется); сессии Hermes state.db (Telegram, голос) не
    переносятся. Один поллер на токен: `app-agent-host-personal` зависит от
    `app-voice-runtime`, а новый voice-proxy занимает host-порт 8643 только
    после завершения пода Hermes. Данные Hermes не удалены: PV/PVC
    `runtime-hermes` (Retain, `helm.sh/resource-policy: keep`) на узле K3s в
    `/srv/k3s/volumes/runtime-hermes`; копия перед выводом — `tar` в
    `local-data/local/backups`, далее ночной vzdump VM K3s. Удаление тома,
    путей OpenBao `k8s/home-assistant/hermes-{environment,config,chat-relay}`,
    поля `infra/kubernetes/values-private#hermes_private_yaml`, блока
    `workloads.hermes` в `runtime-values` (chart его уже не рендерит) и
    пакетов GHCR `hermes`/`hermes-config` — отдельным решением владельца
    (`PENDING.md`).
76. **Образы сервисов тянет Flux image automation (2026-12).** На merge CI
    только ставит тег `1.0.<N>` (N — `git rev-list --count --first-parent`
    `develop`) на проверенный `tree-<hash>`. ImageRepository/ImagePolicy на
    каждый образ (`filterTags ^1\.0\.[0-9]+$`, semver,
    `digestReflectionPolicy: Always`) и ImageUpdateAutomation `home-app-pins`
    пишут setter'ами в `deploy/home-apps`, не в защищённый `develop`;
    отдельный deploy key с правом записи (`k8s/flux-system/git-deploy-key-write`),
    read-only ключ остаётся у `flux-pins`. Принудительно — Receiver
    `deploy-now` (`generic`, токен `k8s/flux-system/receiver-token`) через
    публичный путь `/hook/` того же ingress; его зовут job `notify-flux`
    после публикации и workflow `deploy-now`. Job `pins`, `_pin.yml`,
    `pins.mjs` и режим образов `promote.mjs` удалены.
77. **Станцию обновляет station-updater в K3s, без approve (2026-12).**
    Approve в Environment `Station` существовал только потому, что job держал
    VPN- и OpenBao-секреты. Deployment `home-assistant/station-updater`
    (stdlib Python в pinned `python:3.13-alpine`, код из ConfigMap) раз в 30 с
    читает `ImagePolicy/pulsar-firmware` (`^v\d+\.\d+\.\d+$`, semver) и
    ставит версию новее `installed_version` через HA (`update_entity`,
    `update.install`, 90 с стабильности, `motion_allow`). Даунгрейд не
    делает. Откат — supervise.sh станции (`.prev`); версия, после которой
    станция откатилась или не поднялась, помечается failed и не ставится
    повторно до нажатия `input_button.station_firmware_update`. Кнопка и
    Receiver `deploy-now` запрашивают немедленный скан `pulsar-firmware`.
    `_station-deploy.yml`, `deploy-home-manual.yml` и job'ы `station-version`
    удалены.
78. **Настольные юниты обновляются сами (2026-12).** `bulb-engine` на
    Windows раз в `update.hours` (6) берёт наибольший тег `X.Y.Z`
    `bulb-engine-windows`, сверяет blob digest и `SHA256SUMS`, меняет exe
    через `.new`/`.old` и перезапускается; `bulb-engine update` — вручную.
    Даунгрейд от записанного `release.json` не делается. Logon provider
    горячо не меняется (DLL держит LogonUI): движок с
    `update.logon_provider` кладёт проверенный DLL в staging, а SYSTEM-задача
    `HomeKompLogonApplyStaged` при загрузке перепроверяет его по
    `SHA256SUMS` из GHCR и ставит. macOS-движок в GHCR не публикуется.
79. **Merge собирает и публикует, promotion нет (2026-12).** PR CI только
    собирает и тестирует; `deploy-home` на merge собирает затронутые юниты и
    публикует: образы `1.0.<N>` (`_unit.yml`, `publish: true`), native —
    теги версии (`_native.yml`, `publish: true`, `publish-oci.sh`). Тегов
    `tree-<hash>`, `promote.mjs`, `deploy_base.mjs`, PR-head и history
    fallback, `native / version guard` и concurrency-группы `deploy-home`
    больше нет; база роутинга — `github.event.before`. Заменяет решение 36.
80. **Публикация только с develop (2026-12).** PR CI (`ci.yml` → `_ci.yml`) не
    получает `packages: write` и `attestations: write`: `_unit.yml` собирает
    образы без push, `_native.yml` ничего не публикует. Push и attestation —
    отдельные reusable `_unit-publish.yml` и `_native-publish.yml`, их зовут
    только `_deploy-home.yml` и `deploy-services.yml`, publish-job'ы и `select`
    пересборки стоят под `github.ref == 'refs/heads/develop'`
    (`publishPermissionProblems` в `ci:units`). Цена — образы на merge
    собираются вторым job'ом (часть решения 51 про один job больше не верна
    для публикации). Апдейтеры `bulb-engine` и logon provider принимают только
    файлы с SLSA provenance из `refs/heads/develop` этих двух workflow;
    Sigstore-подпись бандла проверяется криптографически (`sigstore-verify`
    с провайдером на `ring`, SAN `_native-publish.yml@refs/heads/develop`,
    Build Config URI — один из двух workflow), `apply-staged.ps1` вызывает
    для этого `bulb-engine verify-release`.
81. **Linux Bazel-юниты в PR — один job `bazel-linux` (2026-12).** Вместо
    матрицы по юниту `_ci.yml` запускает один job: объединение целей всех
    затронутых `bazel`-юнитов, один `bazel test --keep_going
    --build_tests_only=false` (`mise run ci:union`), один restore кэшей
    Rust/Bazel, образы без push тем же сервером, отчёт по каждой цели
    (`bazel_report.mjs`), `gate` читает результат как раньше. Причина:
    матрица платила за checkout, mise, restore кэша и холодный анализ в
    каждом job'е. Тесты под сборочными паттернами теперь запускаются.
    Отдельными остаются native (Windows, станция), pulsar-build
    armhf/aarch64, Android, Python, JS, quality и deploy-control. Публикация
    на `develop` не меняется: `_deploy-home.yml` тестов не гоняет, а сборку
    с push держит в `_unit-publish.yml` с `packages`/`attestations: write`
    и статическими attestation-шагами на юнит (решения 51, 80). Кэши: PR
    ничего не пишет и для mise и zig (`cache_save`, `use-cache`, radio/ssh
    через restore + save), проверка — `workflowCacheWriteProblems` в
    `ci:units` (решение 49). Уточняет решение 51 для PR CI.
82. **`bulb-engine` — движок обоев, Bulb — одни из обоев (2026-12).**
    Ядро (хостинг на рабочем столе, экран блокировки, заставка, цикл
    рендера, звук и `Signal`, now playing, погода, часы, HUD, конфиг,
    установка, самообновление) не знает, что рисуют обои; картинку рисует
    трейт `Wallpaper` в общий render pass до панелей HUD. Встроены `bulb` и
    `shader` (WGSL с прологом и стандартным uniform), выбор — `[wallpaper]`
    с `screens` по имени монитора. Обои — Rust в процессе, без скриптов.
    Имена установки (`bulb-engine`, `Bulb\Wallpaper`, `Bulb.app`,
    `home.bulb.engine`, `bulb/engine.toml`, OCI `bulb-engine-windows`, имя
    субъекта provenance) не меняются: от них зависят самообновление,
    TCC-разрешения и logon provider, а переименование потребовало бы
    двухфазного релиза. Подробно — `solutions/bulb/engine/docs/WALLPAPERS.md`.
83. **Голос не пишет в фиксированный рабочий тред bb (2026-12).** Рабочий
    профиль уже идёт в `agent-host-work` (`work=assistant`), поэтому маршрут
    `thread` в mcp-gateway, `MCP_BB_DISPATCHER_THREAD_ID`, настройка
    плагина `dispatcherThreadId` и ночное сжатие этого треда
    (`compactAt`, расписание `dispatcher-compaction`) удалены: ночное
    сжатие обслуживало только его. Удалена и лента проактивных ответов
    (`updates` в плагине и мосту `bb-dispatch`, `/v1/voice/updates`,
    поллер voice-proxy): она читала только этот тред и озвучивала в
    `voice-work` только в рабочем профиле, то есть других источников у
    неё не было. Режим агента личного профиля работает без неё: utterance
    отдаёт `threadId`/`afterSeq`, поздний ответ прокси забирает через
    `/v1/voice/result`, а сжатие тредов плагина остаётся пороговым в
    `send`. Старое значение маршрута `thread` больше не парсится;
    лишние переменные `MCP_BB_DISPATCHER_THREAD_ID` и `VOICE_UPDATES*`
    игнорируются.
84. **Ядро движка обоев — отдельный крейт без Bulb, пакеты обоев (2026-12).**
    `wallpaper-engine` (`solutions/bulb/engine/core`) не зависит от крейта
    `bulb`; Bulb — крейт `bulb-wallpaper`, приложение `bulb-engine` собирает
    реестр из ядра и Bulb. Аудиопризнаки скопированы в ядро, побитное
    совпадение с `bulb` проверяет тест, а не общая зависимость: крейт `bulb`
    собирается ещё в wasm и Android, и тянуть его в ядро ради 120 строк DSP
    хуже, чем держать копию под тестом. Секции конфига обоев объявляет запись
    реестра, ядро хранит их как таблицы и проверяет через реестр. Пакеты
    обоев (`wallpaper.toml`, WGSL-проходы, текстуры, цели с feedback,
    параметры) загружаются без пересборки, проверяются naga до GPU и при
    любой ошибке откатываются на обои по умолчанию. Скриптов в пакетах нет
    (решение 82). Имена установки не меняются. Подробно —
    `solutions/bulb/engine/docs/WALLPAPERS.md`.
85. **Громкость речи Pulsar — одна настройка (2026-12).** Upstream
    «Assist response gain» (ключ 48, `speech_gain_db`, лимитер пиков)
    убран из форка. Речь уже идёт по «Громкости объявлений» на кривой
    громкости, а второй множитель в дБ поднимал ответы
    над музыкой и дублировал регулировку. Ключ 48 не переиспользуется,
    `speech_gain_db=` в старом `state.conf` игнорируется. Подробно —
    `projects/station/pulsar/RICARDO.md`.
86. **Речь Pulsar всегда громче музыки (2026-12).** «Громкость
    объявлений» стала нижней границей: речь звучит на
    `max(кривая(объявления), кривая(мастер))`, но не выше единичного
    усиления канала (`clamp_gain` в `pulsar-media`). На моделях с
    аппаратной громкостью (Midi) канал не может быть громче мастера, поэтому
    речь идёт на мастере, а запас над музыкой даёт приглушение: музыка во
    время речи не выше `речь − 12 дБ` (фактически ×0,15, −16,5 дБ), с
    прежними рампами. Усиления выше единицы нет, лимитер не нужен. Значение
    по умолчанию — 0 % (речь на мастере). Подробно —
    `projects/station/pulsar/RICARDO.md`.
87. **Кадр обоев на macOS без blit и compute (2026-12).** Драйвер Metal
    на Apple Silicon держит около 90 МБ пулов, пока в кадрах есть blit
    или compute, даже одна запись uniform на 16 байт. Поэтому uniform
    кадра пишутся в отображаемые буферы (`MAPPABLE_PRIMARY_BUFFERS`, три
    слота), а проба HUD при стабильном фоне копирует строки раз в 8 с, а
    не раз в 0.25 с. На Windows путь прежний. Новый код рендера не должен
    добавлять копии, compute или `write_buffer` в каждый кадр. Подробно —
    `solutions/bulb/engine/README.md` (память на macOS).

88. **Проба HUD на macOS без копии из drawable (2026-12).** Под музыку
    проба адаптивной палитры идёт раз в 0.25 с, и `copy_texture_to_buffer`
    держал пул драйвера из решения 87: на двух экранах footprint 342 МБ
    против 258 МБ без адаптации. На Metal строки под панелями читает
    render pass: drawable как read-only storage-текстура, запись в буфер
    `STORAGE | MAP_READ`. Частота и палитра прежние, footprint 258 МБ. На
    DX12 и Vulkan проба копирует, как раньше. Подробно —
    `solutions/bulb/engine/README.md` (адаптация к фону, память на macOS).
